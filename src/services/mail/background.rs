use super::*;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
pub struct Background(Arc<AtomicBool>);
impl Drop for Background {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
/// Owned by the primary process, so receipt continues while the island is collapsed.
pub fn start_background() -> Background {
    let stopped = Arc::new(AtomicBool::new(false));
    let quit = stopped.clone();
    std::thread::spawn(move || {
        let mut next: HashMap<String, (Account, Instant)> = HashMap::new();
        while !quit.load(Ordering::Relaxed) {
            if let Ok(rows) = accounts() {
                next.retain(|id, _| rows.iter().any(|a| &a.id == id));
                for account in rows {
                    if quit.load(Ordering::Relaxed) {
                        break;
                    }
                    let due = due(&account, &next, Instant::now());
                    if due {
                        let count = snapshot(&account.id, "INBOX")
                            .map(|s| s.messages.len())
                            .unwrap_or(100)
                            .clamp(100, 1000);
                        if let Err(error) =
                            guarded("自动收取", || sync(&account, "INBOX", count))
                        {
                            super::store::sync_error(&account.id, "INBOX", &error);
                        }
                        let interval = account.interval.clamp(30, 1800);
                        next.insert(
                            account.id.clone(),
                            (account, Instant::now() + Duration::from_secs(interval)),
                        );
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    Background(stopped)
}

fn due(account: &Account, next: &HashMap<String, (Account, Instant)>, now: Instant) -> bool {
    account.auto_receive
        && next
            .get(&account.id)
            .is_none_or(|(old, at)| old != account || now >= *at)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn receiving_obeys_interval_disable_and_credential_changes() {
        let now = Instant::now();
        let mut account = Account {
            id: "one".into(),
            ..Default::default()
        };
        let mut next = HashMap::new();
        assert!(due(&account, &next, now));
        next.insert(
            account.id.clone(),
            (account.clone(), now + Duration::from_secs(60)),
        );
        assert!(!due(&account, &next, now + Duration::from_secs(59)));
        assert!(due(&account, &next, now + Duration::from_secs(60)));
        account.secret = "new credential".into();
        assert!(due(&account, &next, now));
        account.auto_receive = false;
        assert!(!due(&account, &next, now + Duration::from_secs(61)));
    }
}
