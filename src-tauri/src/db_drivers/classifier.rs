// Database Query Safety Classifier
//
// Classifies database queries/commands into three safety tiers, mirroring
// `shell::classifier`'s model but scoped to query semantics per
// `DatabaseType`:
//   Tier 1 — Auto-execute (read-only, no side effects)
//   Tier 2 — User approval required (may modify data)
//   Tier 3 — Always deny (destructive / schema-altering / admin-only)
//
// Used exclusively by the AI tool-calling path (`execute_database_query` in
// `ai/tools.rs` + its dispatch handler in `commands/ai.rs`) — the existing
// GUI query editor (`commands/database.rs::execute_database_query`) has no
// tier gate, since a human explicitly typing and running a query there is
// already the approval.

use super::types::DatabaseType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryTier {
    Tier1,
    Tier2,
    Tier3,
}

#[derive(Debug, Clone)]
pub struct QueryClassification {
    pub tier: QueryTier,
    pub reasoning: String,
}

/// Classifies a query/command string for the given database type.
pub fn classify_query(db_type: DatabaseType, query: &str) -> QueryClassification {
    match db_type {
        // Cassandra's CQL is SQL-like enough to share the same keyword set.
        DatabaseType::PostgreSQL | DatabaseType::MySQL | DatabaseType::Cassandra => {
            classify_sql(query)
        }
        DatabaseType::Redis => classify_redis(query),
        DatabaseType::MongoDB => classify_mongo(query),
    }
}

const SQL_TIER3_KEYWORDS: &[&str] = &["DROP", "TRUNCATE", "ALTER", "GRANT", "REVOKE", "CREATE"];
const SQL_TIER2_KEYWORDS: &[&str] = &["INSERT", "UPDATE", "DELETE", "MERGE", "REPLACE"];
const SQL_TIER1_KEYWORDS: &[&str] = &["SELECT", "SHOW", "EXPLAIN", "DESCRIBE", "DESC", "WITH"];

/// Not a real SQL parser (no string/comment awareness) — deliberately
/// conservative instead: this is the only gate on the AI tool-calling path,
/// so a first-token-only check is a real bypass (`SELECT 1; DROP TABLE
/// users` looks Tier1 by its first word; a data-modifying CTE like `WITH x
/// AS (DELETE FROM sessions RETURNING *) SELECT * FROM x` is fully valid
/// PostgreSQL and also starts with a Tier1 keyword). Scans the whole
/// statement for Tier2/3 keywords before trusting the first word, and
/// denies outright on stacked statements rather than trying to classify
/// each one.
fn classify_sql(query: &str) -> QueryClassification {
    if has_multiple_statements(query) {
        return QueryClassification {
            tier: QueryTier::Tier3,
            reasoning: "Multiple statements detected (stacked via ';') — denied".to_string(),
        };
    }

    let upper = query.to_uppercase();
    let first_word = first_word_upper(query);

    if contains_word(&upper, SQL_TIER3_KEYWORDS) {
        return QueryClassification {
            tier: QueryTier::Tier3,
            reasoning: "Contains a destructive/schema-altering keyword".to_string(),
        };
    }
    if contains_word(&upper, SQL_TIER2_KEYWORDS) {
        return QueryClassification {
            tier: QueryTier::Tier2,
            reasoning: "Contains a data-modifying keyword and requires approval".to_string(),
        };
    }
    if SQL_TIER1_KEYWORDS.contains(&first_word.as_str()) {
        return QueryClassification {
            tier: QueryTier::Tier1,
            reasoning: format!("{first_word} is read-only"),
        };
    }
    // Anything unrecognized defaults to Tier 2 — safer to ask for approval
    // than to silently auto-run an unrecognized statement.
    QueryClassification {
        tier: QueryTier::Tier2,
        reasoning: format!("{first_word} may modify data and requires approval"),
    }
}

/// True if the query has more than one statement (a `;` with non-empty
/// content after it, ignoring a single harmless trailing `;`).
fn has_multiple_statements(query: &str) -> bool {
    let trimmed = query.trim();
    let without_trailing_semi = trimmed.strip_suffix(';').unwrap_or(trimmed);
    without_trailing_semi.contains(';')
}

/// Word-boundary keyword search: tokenizes on non-alphanumeric/underscore
/// characters so e.g. `updated_at` (a column name) doesn't false-positive
/// on the `UPDATE` keyword.
fn contains_word(upper_text: &str, keywords: &[&str]) -> bool {
    let tokens: std::collections::HashSet<&str> = upper_text
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty())
        .collect();
    keywords.iter().any(|k| tokens.contains(k))
}

const REDIS_TIER3_COMMANDS: &[&str] = &["FLUSHALL", "FLUSHDB", "SHUTDOWN", "CONFIG"];
const REDIS_TIER1_COMMANDS: &[&str] = &[
    "GET", "MGET", "INFO", "KEYS", "TTL", "PTTL", "EXISTS", "TYPE", "STRLEN", "SCAN", "HGET",
    "HGETALL", "LRANGE", "SMEMBERS", "ZRANGE", "DBSIZE", "PING",
];

fn classify_redis(query: &str) -> QueryClassification {
    let first_word = first_word_upper(query);

    if REDIS_TIER3_COMMANDS.contains(&first_word.as_str()) {
        return QueryClassification {
            tier: QueryTier::Tier3,
            reasoning: format!("{first_word} is a destructive/admin Redis command"),
        };
    }
    if REDIS_TIER1_COMMANDS.contains(&first_word.as_str()) {
        return QueryClassification {
            tier: QueryTier::Tier1,
            reasoning: format!("{first_word} is a read-only Redis command"),
        };
    }
    QueryClassification {
        tier: QueryTier::Tier2,
        reasoning: format!("{first_word} may modify data and requires approval"),
    }
}

const MONGO_TIER3_METHODS: &[&str] = &["dropDatabase", "dropCollection", "drop"];
const MONGO_TIER2_METHODS: &[&str] = &[
    "insertOne",
    "insertMany",
    "insert",
    "updateOne",
    "updateMany",
    "update",
    "deleteOne",
    "deleteMany",
    "remove",
    "replaceOne",
    "findOneAndUpdate",
    "findOneAndDelete",
    "findOneAndReplace",
    "bulkWrite",
    "renameCollection",
    "save",
];
const MONGO_TIER1_METHODS: &[&str] = &[
    "find",
    "aggregate",
    "count",
    "countDocuments",
    "estimatedDocumentCount",
    "distinct",
    "explain",
];

/// Mongo queries are JS-shaped (e.g. `db.users.find({...})` or
/// `db.users.find({}).forEach(d => db.users.deleteOne({_id: d._id}))`) —
/// match on method names via `.methodName(` anywhere in the string, not the
/// first token. Checked in destructive -> mutating -> read-only order so a
/// mutation nested inside an otherwise-read-only chain (like the forEach
/// example above) is still caught, rather than short-circuiting on whichever
/// method happens to appear first.
fn classify_mongo(query: &str) -> QueryClassification {
    for method in MONGO_TIER3_METHODS {
        if query.contains(&format!(".{method}(")) {
            return QueryClassification {
                tier: QueryTier::Tier3,
                reasoning: format!("{method} is a destructive MongoDB operation"),
            };
        }
    }
    for method in MONGO_TIER2_METHODS {
        if query.contains(&format!(".{method}(")) {
            return QueryClassification {
                tier: QueryTier::Tier2,
                reasoning: format!("{method} may modify data and requires approval"),
            };
        }
    }
    for method in MONGO_TIER1_METHODS {
        if query.contains(&format!(".{method}(")) {
            return QueryClassification {
                tier: QueryTier::Tier1,
                reasoning: format!("{method} is a read-only MongoDB operation"),
            };
        }
    }
    QueryClassification {
        tier: QueryTier::Tier2,
        reasoning: "Unrecognized or mutating MongoDB operation requires approval".to_string(),
    }
}

fn first_word_upper(query: &str) -> String {
    query.split_whitespace().next().unwrap_or("").to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sql_select_is_tier1() {
        let result = classify_query(DatabaseType::PostgreSQL, "SELECT * FROM users");
        assert_eq!(result.tier, QueryTier::Tier1);
    }

    #[test]
    fn test_sql_lowercase_select_is_tier1() {
        let result = classify_query(DatabaseType::MySQL, "select id from orders limit 10");
        assert_eq!(result.tier, QueryTier::Tier1);
    }

    #[test]
    fn test_sql_update_is_tier2() {
        let result = classify_query(DatabaseType::PostgreSQL, "UPDATE users SET active = false");
        assert_eq!(result.tier, QueryTier::Tier2);
    }

    #[test]
    fn test_sql_stacked_statement_is_denied() {
        // A Tier-1-looking first statement hiding a destructive second one.
        let result = classify_query(DatabaseType::PostgreSQL, "SELECT 1; DROP TABLE users;");
        assert_eq!(result.tier, QueryTier::Tier3);
    }

    #[test]
    fn test_sql_mutating_cte_is_not_tier1() {
        // Valid PostgreSQL: a data-modifying CTE wrapped in an outer SELECT.
        // First word is WITH/SELECT-shaped, but the whole statement deletes.
        let result = classify_query(
            DatabaseType::PostgreSQL,
            "WITH x AS (DELETE FROM sessions RETURNING *) SELECT * FROM x",
        );
        assert_ne!(result.tier, QueryTier::Tier1);
    }

    #[test]
    fn test_sql_column_named_updated_at_does_not_false_positive() {
        // Word-boundary check: "updated_at" must not match the "UPDATE" keyword.
        let result = classify_query(
            DatabaseType::PostgreSQL,
            "SELECT updated_at FROM users LIMIT 1",
        );
        assert_eq!(result.tier, QueryTier::Tier1);
    }

    #[test]
    fn test_sql_delete_is_tier2() {
        let result = classify_query(DatabaseType::PostgreSQL, "DELETE FROM sessions");
        assert_eq!(result.tier, QueryTier::Tier2);
    }

    #[test]
    fn test_sql_insert_is_tier2() {
        let result = classify_query(DatabaseType::MySQL, "INSERT INTO logs VALUES (1)");
        assert_eq!(result.tier, QueryTier::Tier2);
    }

    #[test]
    fn test_sql_drop_table_is_tier3() {
        let result = classify_query(DatabaseType::PostgreSQL, "DROP TABLE users");
        assert_eq!(result.tier, QueryTier::Tier3);
    }

    #[test]
    fn test_sql_truncate_is_tier3() {
        let result = classify_query(DatabaseType::MySQL, "TRUNCATE orders");
        assert_eq!(result.tier, QueryTier::Tier3);
    }

    #[test]
    fn test_cassandra_uses_sql_keywords() {
        let result = classify_query(DatabaseType::Cassandra, "SELECT * FROM keyspace.table");
        assert_eq!(result.tier, QueryTier::Tier1);
        let result = classify_query(DatabaseType::Cassandra, "DROP TABLE keyspace.table");
        assert_eq!(result.tier, QueryTier::Tier3);
    }

    #[test]
    fn test_redis_get_is_tier1() {
        let result = classify_query(DatabaseType::Redis, "GET session:123");
        assert_eq!(result.tier, QueryTier::Tier1);
    }

    #[test]
    fn test_redis_set_is_tier2() {
        let result = classify_query(DatabaseType::Redis, "SET session:123 value");
        assert_eq!(result.tier, QueryTier::Tier2);
    }

    #[test]
    fn test_redis_flushall_is_tier3() {
        let result = classify_query(DatabaseType::Redis, "FLUSHALL");
        assert_eq!(result.tier, QueryTier::Tier3);
    }

    #[test]
    fn test_mongo_find_is_tier1() {
        let result = classify_query(DatabaseType::MongoDB, "db.users.find({active: true})");
        assert_eq!(result.tier, QueryTier::Tier1);
    }

    #[test]
    fn test_mongo_update_one_is_tier2() {
        let result = classify_query(
            DatabaseType::MongoDB,
            "db.users.updateOne({_id: 1}, {$set: {active: false}})",
        );
        assert_eq!(result.tier, QueryTier::Tier2);
    }

    #[test]
    fn test_mongo_drop_collection_is_tier3() {
        let result = classify_query(DatabaseType::MongoDB, "db.users.dropCollection()");
        assert_eq!(result.tier, QueryTier::Tier3);
    }

    #[test]
    fn test_mongo_drop_database_is_tier3() {
        let result = classify_query(DatabaseType::MongoDB, "db.dropDatabase()");
        assert_eq!(result.tier, QueryTier::Tier3);
    }

    #[test]
    fn test_mongo_nested_mutation_inside_read_is_tier2() {
        // A read-looking chain (find/forEach) hiding a mutation inside the
        // callback — must not classify as Tier1 just because "find(" also
        // appears in the string.
        let result = classify_query(
            DatabaseType::MongoDB,
            "db.users.find({}).forEach(d => db.users.deleteOne({_id: d._id}))",
        );
        assert_eq!(result.tier, QueryTier::Tier2);
    }
}
