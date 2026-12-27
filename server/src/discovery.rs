//! Answers apps that call out on the home network to find a server.
use crate::{util::*, App};
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};
use tokio::net::UdpSocket;

pub async fn run(app: Arc<App>) {
    // Nobody on the network could use the answer
    let only = app.config().only().ok().flatten();
    if only.is_some_and(|a| a.is_loopback()) {
        return;
    }
    let s = match UdpSocket::bind("0.0.0.0:7359").await {
        Ok(s) => s,
        Err(e) => {
            log(format!(
                "apps cannot find this server by themselves: port 7359 is not available ({e})"
            ));
            return;
        }
    };
    let mut b = [0u8; 256];
    loop {
        let Ok((n, from)) = s.recv_from(&mut b).await else {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            continue;
        };
        if !String::from_utf8_lossy(&b[..n])
            .to_lowercase()
            .contains("who is jellyfinserver?")
        {
            continue;
        }
        let Some(ip) = (match only {
            Some(a) if !a.is_unspecified() => Some(a),
            _ => own_address(from).await,
        }) else {
            continue;
        };
        let (name, port) = {
            let c = app.config();
            (c.server_name.clone(), c.port)
        };
        let _ = s
            .send_to(
                json!({
                    "Address": format!("http://{}", SocketAddr::new(ip, port)),
                    "Id": app.store.server_id,
                    "Name": name,
                })
                .to_string()
                .as_bytes(),
                from,
            )
            .await;
    }
}
/// The address of this device as seen by `to`
async fn own_address(to: SocketAddr) -> Option<std::net::IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    s.connect(to).await.ok()?;
    Some(s.local_addr().ok()?.ip())
}
