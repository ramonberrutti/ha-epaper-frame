//! Tells Home Assistant where the frame is, using mDNS.

use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};

const SERVICE: &str = "_epaper-frame._tcp.local.";
/// The Pi's own network. Leaves out others, such as Docker's or a VPN's, whose
/// addresses Home Assistant couldn't reach.
const NETWORKS: [&str; 3] = ["wlan0", "eth0", "end0"];

pub struct Announcer {
    daemon: ServiceDaemon,
    port: u16,
}

impl Announcer {
    pub fn new(port: u16) -> mdns_sd::Result<Self> {
        let daemon = ServiceDaemon::new()?;
        if cfg!(target_os = "linux") {
            daemon.disable_interface(IfKind::All)?;
            daemon.enable_interface(NETWORKS.to_vec())?;
        }
        Ok(Self { daemon, port })
    }

    /// Call again after a change. Address changes are followed by themselves.
    pub fn announce(&self, id: &str, name: &str, pairing: bool) -> mdns_sd::Result<()> {
        let host = format!("epaper-frame-{}.local.", &id[..8]);
        let properties = [
            ("id", id),
            ("name", name),
            ("model", crate::service::MODEL),
            ("api", "1"),
            ("pairing", if pairing { "1" } else { "0" }),
        ];
        let service = ServiceInfo::new(SERVICE, name, &host, "", self.port, &properties[..])?;
        self.daemon.register(service.enable_addr_auto())
    }
}
