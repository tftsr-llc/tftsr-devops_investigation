//! The read-only collections TRCAA offers. The model and the user pick from
//! these; they can never name an artifact, a query or a command of their own.
//!
//! Read-only does not mean passive: some artifacts run the target's own
//! programs (`systemctl`, `system_profiler`), so the collector must be started
//! with a fixed system `PATH`.

/// System family of a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    Windows,
    MacOs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collection {
    System,
    Processes,
    Network,
    Persistence,
    Logins,
}

impl Collection {
    pub const ALL: [Self; 5] = [
        Self::System,
        Self::Processes,
        Self::Network,
        Self::Persistence,
        Self::Logins,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Processes => "processes",
            Self::Network => "network",
            Self::Persistence => "persistence",
            Self::Logins => "logins",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// Artifact names as shipped in the pinned Velociraptor release.
    pub fn artifacts(self, os: Os) -> &'static [&'static str] {
        use Os::*;
        match (self, os) {
            (Self::System, Linux) => &[
                "Generic.Client.Info",
                "Linux.Sys.Users",
                "Linux.Sys.Services",
                "Linux.Proc.Modules",
            ],
            (Self::System, Windows) => &["Generic.Client.Info", "Windows.System.Services"],
            (Self::System, MacOs) => &[
                "Generic.Client.Info",
                "MacOS.System.Users",
                "MacOS.System.Packages",
            ],
            (Self::Processes, Linux) => &["Linux.Sys.Pslist"],
            (Self::Processes, Windows) => &["Windows.System.Pslist"],
            (Self::Processes, MacOs) => &["MacOS.Sys.Pslist"],
            (Self::Network, Linux) => &[
                "Linux.Network.NetstatEnriched",
                "Linux.Proc.Arp",
                "Generic.Network.InterfaceAddresses",
                "Generic.System.HostsFile",
            ],
            (Self::Network, Windows) => &[
                "Windows.Network.NetstatEnriched",
                "Windows.Network.ArpCache",
                "Windows.System.DNSCache",
                "Windows.Network.InterfaceAddresses",
            ],
            (Self::Network, MacOs) => &[
                "MacOS.Network.Netstat",
                "Generic.Network.InterfaceAddresses",
                "Generic.System.HostsFile",
            ],
            (Self::Persistence, Linux) => &[
                "Linux.Sys.Crontab",
                "Linux.Sys.Services",
                "Linux.Ssh.AuthorizedKeys",
                "Linux.Sys.SUID",
            ],
            (Self::Persistence, Windows) => &[
                "Windows.System.TaskScheduler",
                "Windows.System.Services",
                "Windows.Persistence.PermanentWMIEvents",
                "Windows.Persistence.PowershellProfile",
            ],
            (Self::Persistence, MacOs) => &["MacOS.Detection.Autoruns", "MacOS.Sys.SUID"],
            (Self::Logins, Linux) => &["Linux.Sys.LastUserLogin", "Linux.Syslog.SSHLogin"],
            (Self::Logins, Windows) => &[
                "Windows.EventLogs.RDPAuth",
                "Windows.EventLogs.ExplicitLogon",
                "Windows.EventLogs.Cleared",
            ],
            (Self::Logins, MacOs) => &["MacOS.System.Users"],
        }
    }
}

/// A setting of one artifact. `artifacts collect --args` applies to every
/// artifact and fails for those without the parameter, so the run must pass
/// these per artifact, as the `collect()` query does.
pub struct Parameter {
    pub artifact: &'static str,
    pub name: &'static str,
    pub value: &'static str,
}

/// Fixed settings for artifacts whose own defaults miss places that matter:
/// root's keys, and set-id files outside /usr. Callers can add none. Where
/// /bin links into /usr, set-id files are listed under both paths.
pub fn parameters(artifacts: &[&str]) -> Vec<Parameter> {
    const KEYS: &str = "{/root,/home/*}/.ssh/authorized_keys*";
    const SET_ID: &str = "{/usr,/bin,/sbin,/opt,/tmp,/var/tmp,/dev/shm,/root}/**";
    [
        ("Linux.Ssh.AuthorizedKeys", "sshKeyFilesGlob", KEYS),
        ("Linux.Sys.SUID", "GlobExpression", SET_ID),
        ("MacOS.Sys.SUID", "GlobExpression", SET_ID),
    ]
    .into_iter()
    .filter(|(artifact, ..)| artifacts.contains(artifact))
    .map(|(artifact, name, value)| Parameter {
        artifact,
        name,
        value,
    })
    .collect()
}

/// The artifacts for the chosen collections, each once.
pub fn artifacts_for(collections: &[Collection], os: Os) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for name in collections.iter().flat_map(|c| c.artifacts(os)) {
        if !names.contains(name) {
            names.push(name);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_collection_has_artifacts_for_each_system() {
        for collection in Collection::ALL {
            for os in [Os::Linux, Os::Windows, Os::MacOs] {
                let names = collection.artifacts(os);
                assert!(!names.is_empty(), "{collection:?} {os:?}");
                let prefix = match os {
                    Os::Linux => "Linux.",
                    Os::Windows => "Windows.",
                    Os::MacOs => "MacOS.",
                };
                for name in names {
                    assert!(
                        name.starts_with(prefix) || name.starts_with("Generic."),
                        "{name} is not for {os:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn nothing_that_downloads_or_runs_given_commands_is_offered() {
        let banned = [
            "Autoruns",
            "Shell",
            "PowerShell",
            "Query",
            "VQL",
            "Memory",
            "Capture",
            "Remediation",
        ];
        for collection in Collection::ALL {
            for os in [Os::Linux, Os::Windows, Os::MacOs] {
                for name in collection.artifacts(os) {
                    for word in banned {
                        // PowershellProfile reads files; it runs nothing.
                        // MacOS.Detection.Autoruns reads local plists only.
                        if *name != "Windows.Persistence.PowershellProfile"
                            && *name != "MacOS.Detection.Autoruns"
                        {
                            assert!(!name.contains(word), "{name}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_request_is_only_the_curated_names_once_each() {
        let names = artifacts_for(&[Collection::System, Collection::Persistence], Os::Linux);
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), names.len());
        assert!(names.contains(&"Linux.Sys.Services"));
        assert!(artifacts_for(&[], Os::Linux).is_empty());
    }

    #[test]
    fn collections_are_named_for_the_model_and_the_ui() {
        for collection in Collection::ALL {
            assert_eq!(Collection::parse(collection.name()), Some(collection));
        }
        assert_eq!(Collection::parse("Linux.Sys.BashShell"), None);
    }

    #[test]
    fn nothing_that_runs_scripts_on_the_target_is_offered() {
        // LocalAdmins starts PowerShell, which loads the target's profile scripts.
        for collection in Collection::ALL {
            assert!(!collection
                .artifacts(Os::Windows)
                .contains(&"Windows.System.LocalAdmins"));
        }
    }

    #[test]
    fn narrow_default_searches_are_widened() {
        let linux = parameters(&artifacts_for(&[Collection::Persistence], Os::Linux));
        // Each setting belongs to one artifact: given to all, the collector fails.
        let value = |artifact, name| {
            linux
                .iter()
                .find(|p| p.artifact == artifact && p.name == name)
                .unwrap()
                .value
        };
        assert!(value("Linux.Ssh.AuthorizedKeys", "sshKeyFilesGlob").contains("/root"));
        for dir in ["/usr", "/opt", "/tmp", "/root"] {
            assert!(
                value("Linux.Sys.SUID", "GlobExpression").contains(dir),
                "{dir}"
            );
        }
        let mac = parameters(&artifacts_for(&[Collection::Persistence], Os::MacOs));
        assert_eq!(mac[0].artifact, "MacOS.Sys.SUID");
        assert!(parameters(&artifacts_for(&[Collection::Processes], Os::Linux)).is_empty());
    }
}
