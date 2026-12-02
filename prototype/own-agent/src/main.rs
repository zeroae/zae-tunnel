//! THROWAWAY prototype for issue #18: an agent of our own for SSM Port sessions. See README.md.
mod sign;
mod ssm;
mod msg;
mod mgs;
#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("register") => ssm::register(&a[2], &a[3]).await,
        Some("heartbeat") => {
            let reg = ssm::load();
            let c = ssm::role_token(&reg).await.expect("role token failed");
            ssm::heartbeat(&reg, &c).await.expect("heartbeat failed");
        }
        Some("run") => {
            let reg = ssm::load();
            let allowed = a[2].clone();
            let c = std::sync::Arc::new(std::sync::Mutex::new(ssm::role_token(&reg).await.expect("role token failed")));
            println!("agent {} {} serving only {allowed}", ssm::agent_name(), ssm::agent_version());
            let (r2, c2) = (reg.clone(), c.clone());
            tokio::spawn(async move { loop { // heartbeat every 5 min; role credentials refreshed at half their lifetime
                let cur = c2.lock().unwrap().clone();
                if cur.expires - (chrono::Utc::now().timestamp() as f64) < 1800.0 { if let Ok(n) = ssm::role_token(&r2).await { *c2.lock().unwrap() = n; } }
                let cur = c2.lock().unwrap().clone();
                if let Err(e) = ssm::heartbeat(&r2, &cur).await { println!("heartbeat failed: {e}"); }
                tokio::time::sleep(std::time::Duration::from_secs(300)).await; } });
            mgs::control_loop(reg, c, allowed).await;
        }
        _ => eprintln!("usage: own-agent register <activation-id> <code> | heartbeat | run <host:port>"),
    }
}
