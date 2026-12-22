//! A job's conditions (DESIGN §4.3; docs/specs/scheduler.md §5.3), checked
//! when a trigger fires. A condition that doesn't hold makes the run
//! `skipped`, with the reason; it isn't an error and isn't retried.
//!
//! `path_exists` on a dead share and `host_reachable` can block for seconds,
//! so this is called on a runner thread, never on the scheduler's.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::duration;
use crate::jobs::Conditions;

/// The SMB port `host_reachable` tries.
pub const HOST_PORT: u16 = 445;

/// How long `host_reachable` waits in all.
pub const HOST_TIMEOUT: Duration = Duration::from_secs(2);

/// What the conditions ask about the PC. The agent answers from Windows;
/// tests answer what they like.
pub trait Probe {
    /// `None` when Windows doesn't know, which counts as mains power.
    fn on_ac_power(&self) -> Option<bool>;
    fn path_exists(&self, path: &str) -> bool;
    fn host_reachable(&self, host: &str) -> bool;
    /// How long since the last keyboard or mouse input.
    fn idle_time(&self) -> Option<Duration>;
    /// The names of the networks the PC is connected to, as Windows shows
    /// them. `None` when Windows didn't list them.
    fn network_names(&self) -> Option<Vec<String>>;
}

/// The first condition that doesn't hold, as the reason the run is skipped.
/// `None`: all of them hold. `expand` turns a path's tokens into a real path.
pub fn first_unmet(
    conditions: &Conditions,
    expand: impl Fn(&str) -> String,
    probe: &dyn Probe,
) -> Option<String> {
    if let Some(wanted) = conditions.on_ac_power {
        let on_ac = probe.on_ac_power().unwrap_or(true);
        if on_ac != wanted {
            return Some(
                if on_ac {
                    "the PC is on mains power, and the job runs only on battery"
                } else {
                    "the PC is on battery, and the job runs only on mains power"
                }
                .to_string(),
            );
        }
    }
    if let Some(path) = &conditions.path_exists {
        let path = expand(path);
        if !probe.path_exists(&path) {
            return Some(format!("{path} doesn't exist"));
        }
    }
    if let Some(host) = &conditions.host_reachable
        && !probe.host_reachable(host)
    {
        return Some(format!(
            "{host} isn't reachable (port {HOST_PORT}, within {})",
            duration::show(HOST_TIMEOUT)
        ));
    }
    if let Some(wanted) = conditions.idle_for {
        match probe.idle_time() {
            Some(idle) if idle >= wanted => {}
            Some(idle) => {
                return Some(format!(
                    "the PC has been idle for {}, not yet {}",
                    duration::show(idle),
                    duration::show(wanted)
                ));
            }
            None => return Some("Windows didn't say how long the PC has been idle".to_string()),
        }
    }
    if let Some(wanted) = &conditions.network_name {
        match probe.network_names() {
            Some(names) if names.iter().any(|n| same_name(n, wanted)) => {}
            Some(names) if names.is_empty() => {
                return Some(format!(
                    "the PC isn't connected to any network, and the job runs only on \"{wanted}\""
                ));
            }
            Some(names) => {
                return Some(format!(
                    "the PC isn't connected to the network \"{wanted}\" (connected: {})",
                    names.join(", ")
                ));
            }
            None => return Some("Windows didn't list the connected networks".to_string()),
        }
    }
    None
}

/// Network names match whatever their case.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Whether a TCP connection to `host` opens within `timeout` in all, over
/// however many addresses the name has.
pub fn tcp_reachable(host: &str, port: u16, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let Ok(addresses) = (host, port).to_socket_addrs() else {
        return false;
    };
    for address in addresses {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        if TcpStream::connect_timeout(&address, left).is_ok() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    struct Pc {
        on_ac: Option<bool>,
        idle: Option<Duration>,
        networks: Option<&'static [&'static str]>,
    }

    impl Probe for Pc {
        fn on_ac_power(&self) -> Option<bool> {
            self.on_ac
        }
        fn path_exists(&self, path: &str) -> bool {
            path == r"E:\there"
        }
        fn host_reachable(&self, host: &str) -> bool {
            host == "nas"
        }
        fn idle_time(&self) -> Option<Duration> {
            self.idle
        }
        fn network_names(&self) -> Option<Vec<String>> {
            self.networks
                .map(|names| names.iter().map(|n| n.to_string()).collect())
        }
    }

    const PC: Pc = Pc {
        on_ac: Some(true),
        idle: Some(Duration::from_secs(300)),
        networks: Some(&["Home WiFi", "Lab VPN"]),
    };

    fn check(conditions: Conditions, pc: &Pc) -> Option<String> {
        first_unmet(&conditions, |p| p.replace("{LD_DRIVE}", "E:"), pc)
    }

    #[test]
    fn a_network_name_matches_whatever_its_case() {
        let named = |name: &str| Conditions {
            network_name: Some(name.into()),
            ..Conditions::default()
        };
        assert_eq!(check(named("Home WiFi"), &PC), None);
        assert_eq!(check(named("home wifi"), &PC), None);
        assert_eq!(check(named("LAB VPN"), &PC), None);
        assert_eq!(
            check(named("Office"), &PC).as_deref(),
            Some(
                "the PC isn't connected to the network \"Office\" (connected: Home WiFi, Lab VPN)"
            )
        );
        // Part of a name isn't the name.
        assert!(check(named("Home"), &PC).is_some());

        let offline = Pc {
            networks: Some(&[]),
            ..PC
        };
        assert_eq!(
            check(named("Home WiFi"), &offline).as_deref(),
            Some("the PC isn't connected to any network, and the job runs only on \"Home WiFi\"")
        );
        let unknown = Pc {
            networks: None,
            ..PC
        };
        assert_eq!(
            check(named("Home WiFi"), &unknown).as_deref(),
            Some("Windows didn't list the connected networks")
        );
    }

    #[test]
    fn no_conditions_and_conditions_that_hold_let_the_run_go() {
        assert_eq!(check(Conditions::default(), &PC), None);
        let all = Conditions {
            on_ac_power: Some(true),
            path_exists: Some(r"{LD_DRIVE}\there".into()),
            host_reachable: Some("nas".into()),
            idle_for: Some(Duration::from_secs(300)),
            network_name: Some("lab vpn".into()),
        };
        assert_eq!(check(all, &PC), None);
    }

    #[test]
    fn each_condition_that_fails_gives_its_reason() {
        let battery = Pc {
            on_ac: Some(false),
            ..PC
        };
        let c = |f: fn(&mut Conditions)| {
            let mut c = Conditions::default();
            f(&mut c);
            c
        };
        assert_eq!(
            check(c(|c| c.on_ac_power = Some(true)), &battery).as_deref(),
            Some("the PC is on battery, and the job runs only on mains power")
        );
        assert_eq!(
            check(c(|c| c.on_ac_power = Some(false)), &PC).as_deref(),
            Some("the PC is on mains power, and the job runs only on battery")
        );
        assert_eq!(
            check(c(|c| c.path_exists = Some(r"{LD_DRIVE}\gone".into())), &PC).as_deref(),
            Some(r"E:\gone doesn't exist")
        );
        assert_eq!(
            check(c(|c| c.host_reachable = Some("other".into())), &PC).as_deref(),
            Some("other isn't reachable (port 445, within 2s)")
        );
        assert_eq!(
            check(c(|c| c.idle_for = Some(Duration::from_secs(600))), &PC).as_deref(),
            Some("the PC has been idle for 5m, not yet 10m")
        );
    }

    #[test]
    fn what_windows_does_not_know() {
        let unknown = Pc {
            on_ac: None,
            idle: None,
            ..PC
        };
        // An unknown power state counts as mains.
        let mains = Conditions {
            on_ac_power: Some(true),
            ..Conditions::default()
        };
        assert_eq!(check(mains, &unknown), None);
        let idle = Conditions {
            idle_for: Some(Duration::from_secs(60)),
            ..Conditions::default()
        };
        assert_eq!(
            check(idle, &unknown).as_deref(),
            Some("Windows didn't say how long the PC has been idle")
        );
    }

    #[test]
    fn the_first_failure_is_the_reason() {
        let both = Conditions {
            path_exists: Some(r"E:\gone".into()),
            host_reachable: Some("other".into()),
            ..Conditions::default()
        };
        assert_eq!(check(both, &PC).as_deref(), Some(r"E:\gone doesn't exist"));
    }

    #[test]
    fn tcp_reachable_finds_a_listener_and_gives_up_on_a_closed_port() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("its address").port();
        assert!(tcp_reachable("127.0.0.1", port, HOST_TIMEOUT));
        drop(listener);
        let start = Instant::now();
        assert!(!tcp_reachable("127.0.0.1", port, HOST_TIMEOUT));
        assert!(!tcp_reachable("no such host.invalid", port, HOST_TIMEOUT));
        assert!(start.elapsed() < Duration::from_secs(30));
    }
}
