use crate::ai::{ParameterProperty, Tool, ToolParameters};
use std::collections::HashMap;

/// A saved kubeconfig, as surfaced to the AI for cluster selection by name.
pub struct KubeconfigSummary {
    pub name: String,
    pub context: String,
}

/// A saved database connection, as surfaced to the AI for selection by name.
pub struct DatabaseConnectionSummary {
    pub name: String,
    pub db_type: String,
}

/// Get all statically-registered tools for AI function calling, with the
/// shell tool's kubeconfig parameter and the database tool's connection
/// parameter populated from the caller's saved entities so the model can
/// target a specific cluster/connection by name.
pub fn get_available_tools(
    kubeconfigs: &[KubeconfigSummary],
    db_connections: &[DatabaseConnectionSummary],
) -> Vec<Tool> {
    vec![
        get_add_ado_comment_tool(),
        get_execute_shell_command_tool(kubeconfigs),
        get_execute_database_query_tool(db_connections),
    ]
}

/// Load saved kubeconfigs from the DB for tool-schema generation. Returns an
/// empty list (not an error) if the table can't be read, so a DB hiccup
/// degrades to "no named-cluster selection" rather than failing chat entirely.
pub fn list_kubeconfig_summaries(state: &crate::state::AppState) -> Vec<KubeconfigSummary> {
    let db = match state.db.lock() {
        Ok(db) => db,
        Err(_) => return Vec::new(),
    };
    let mut stmt = match db.prepare("SELECT name, context FROM kubeconfig_files ORDER BY name") {
        Ok(stmt) => stmt,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map([], |row| {
        Ok(KubeconfigSummary {
            name: row.get(0)?,
            context: row.get(1)?,
        })
    });
    match rows {
        Ok(rows) => rows.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

/// Load saved database connections from the DB for tool-schema generation.
/// Same degrade-to-empty behavior as `list_kubeconfig_summaries`.
pub fn list_database_connection_summaries(
    state: &crate::state::AppState,
) -> Vec<DatabaseConnectionSummary> {
    let db = match state.db.lock() {
        Ok(db) => db,
        Err(_) => return Vec::new(),
    };
    let mut stmt = match db.prepare("SELECT name, db_type FROM database_connections ORDER BY name")
    {
        Ok(stmt) => stmt,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map([], |row| {
        Ok(DatabaseConnectionSummary {
            name: row.get(0)?,
            db_type: row.get(1)?,
        })
    });
    match rows {
        Ok(rows) => rows.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

/// Fetch tools from all connected, enabled MCP servers.
pub async fn get_enabled_mcp_tools(state: &crate::state::AppState) -> Vec<Tool> {
    crate::mcp::adapter::get_enabled_mcp_tools(state)
        .await
        .unwrap_or_default()
}

/// Tool definition for adding comments to Azure DevOps work items
fn get_add_ado_comment_tool() -> Tool {
    let mut properties = HashMap::new();

    properties.insert(
        "work_item_id".to_string(),
        ParameterProperty {
            prop_type: "integer".to_string(),
            description: "The Azure DevOps work item ID (ticket number) to add the comment to"
                .to_string(),
            enum_values: None,
        },
    );

    properties.insert(
        "comment_text".to_string(),
        ParameterProperty {
            prop_type: "string".to_string(),
            description: "The text content of the comment to add to the work item".to_string(),
            enum_values: None,
        },
    );

    Tool {
        name: "add_ado_comment".to_string(),
        description: "Add a comment to an Azure DevOps work item (ticket). Use this when the user asks you to add a comment, update a ticket, or provide information to a ticket.".to_string(),
        parameters: ToolParameters {
            param_type: "object".to_string(),
            properties,
            required: vec!["work_item_id".to_string(), "comment_text".to_string()],
        },
    }
}

/// Tool definition for executing shell commands with safety classification
fn get_execute_shell_command_tool(kubeconfigs: &[KubeconfigSummary]) -> Tool {
    let mut properties = HashMap::new();

    properties.insert(
        "command".to_string(),
        ParameterProperty {
            prop_type: "string".to_string(),
            description: "Shell command to execute. Supports kubectl, pvesh, qm, and general shell commands. Read-only commands execute automatically. Mutating commands require user approval.".to_string(),
            enum_values: None,
        },
    );

    properties.insert(
        "working_directory".to_string(),
        ParameterProperty {
            prop_type: "string".to_string(),
            description: "Optional working directory for command execution".to_string(),
            enum_values: None,
        },
    );

    let kubeconfig_description = if kubeconfigs.is_empty() {
        "Name of a saved kubeconfig to target a specific cluster for kubectl commands. No kubeconfigs are currently saved, so omit this parameter.".to_string()
    } else {
        "Name of a saved kubeconfig to target a specific cluster for kubectl commands. Omit to use the default/active kubeconfig.".to_string()
    };
    let kubeconfig_names: Vec<String> = kubeconfigs.iter().map(|k| k.name.clone()).collect();

    properties.insert(
        "kubeconfig_id".to_string(),
        ParameterProperty {
            prop_type: "string".to_string(),
            description: kubeconfig_description,
            enum_values: if kubeconfig_names.is_empty() {
                None
            } else {
                Some(kubeconfig_names)
            },
        },
    );

    Tool {
        name: "execute_shell_command".to_string(),
        description: "Execute shell commands with automatic safety classification. Tier 1 (read-only): kubectl get/describe/logs, cat, grep, ls - execute automatically. Tier 2 (mutating): kubectl apply/delete/scale, chmod, systemctl restart - require user approval. Tier 3 (destructive): rm -rf, shutdown, mkfs - always denied.".to_string(),
        parameters: ToolParameters {
            param_type: "object".to_string(),
            properties,
            required: vec!["command".to_string()],
        },
    }
}

/// Tool definition for querying a saved database connection with safety
/// classification, mirroring `execute_shell_command`'s tier model.
fn get_execute_database_query_tool(connections: &[DatabaseConnectionSummary]) -> Tool {
    let mut properties = HashMap::new();

    let connection_description = if connections.is_empty() {
        "Name of a saved database connection to query. No database connections are currently saved, so this tool cannot be used yet.".to_string()
    } else {
        "Name of a saved database connection to query.".to_string()
    };
    let connection_names: Vec<String> = connections.iter().map(|c| c.name.clone()).collect();

    properties.insert(
        "connection_name".to_string(),
        ParameterProperty {
            prop_type: "string".to_string(),
            description: connection_description,
            enum_values: if connection_names.is_empty() {
                None
            } else {
                Some(connection_names)
            },
        },
    );

    properties.insert(
        "query".to_string(),
        ParameterProperty {
            prop_type: "string".to_string(),
            description: "The query/command to run against the connection: SQL for PostgreSQL/MySQL/Cassandra, a Redis command (e.g. GET key), or a MongoDB shell-style call (e.g. db.collection.find({...})).".to_string(),
            enum_values: None,
        },
    );

    Tool {
        name: "execute_database_query".to_string(),
        description: "Query a saved database connection by name, with automatic safety classification. Supports PostgreSQL, MySQL, MongoDB, Redis, and Cassandra. Tier 1 (read-only): SELECT/SHOW/EXPLAIN, Redis GET/INFO/KEYS, Mongo find/aggregate - execute automatically. Tier 2 (mutating): INSERT/UPDATE/DELETE, Redis SET/DEL, Mongo updateOne/insertOne/deleteOne - require user approval. Tier 3 (destructive): DROP/TRUNCATE/ALTER, Redis FLUSHALL/FLUSHDB, Mongo dropDatabase/dropCollection - always denied.".to_string(),
        parameters: ToolParameters {
            param_type: "object".to_string(),
            properties,
            required: vec!["connection_name".to_string(), "query".to_string()],
        },
    }
}
