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

const SQL_TIER3_KEYWORDS: &[&str] = &["DROP", "TRUNCATE", "ALTER", "GRANT", "REVOKE"];
const SQL_TIER1_KEYWORDS: &[&str] = &["SELECT", "SHOW", "EXPLAIN", "DESCRIBE", "DESC", "WITH"];

fn classify_sql(query: &str) -> QueryClassification {
    let first_word = first_word_upper(query);

    if SQL_TIER3_KEYWORDS.contains(&first_word.as_str()) {
        return QueryClassification {
            tier: QueryTier::Tier3,
            reasoning: format!("{first_word} is a destructive/schema-altering statement"),
        };
    }
    if SQL_TIER1_KEYWORDS.contains(&first_word.as_str()) {
        return QueryClassification {
            tier: QueryTier::Tier1,
            reasoning: format!("{first_word} is read-only"),
        };
    }
    // INSERT/UPDATE/DELETE and anything unrecognized default to Tier 2 —
    // safer to ask for approval than to silently auto-run an unrecognized
    // mutating statement.
    QueryClassification {
        tier: QueryTier::Tier2,
        reasoning: format!("{first_word} may modify data and requires approval"),
    }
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
const MONGO_TIER1_METHODS: &[&str] = &[
    "find",
    "aggregate",
    "count",
    "countDocuments",
    "distinct",
    "explain",
];

fn classify_mongo(query: &str) -> QueryClassification {
    // Mongo queries are JS-shaped (e.g. `db.users.find({...})` or
    // `db.users.deleteOne({...})`) — match on the method name via
    // `.methodName(`, not the first whitespace-delimited token like SQL/Redis.
    for method in MONGO_TIER3_METHODS {
        if query.contains(&format!(".{method}(")) {
            return QueryClassification {
                tier: QueryTier::Tier3,
                reasoning: format!("{method} is a destructive MongoDB operation"),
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
        let result =
            classify_query(DatabaseType::PostgreSQL, "UPDATE users SET active = false");
        assert_eq!(result.tier, QueryTier::Tier2);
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
}
