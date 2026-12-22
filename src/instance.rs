//! Only one CaVault may run per data folder. Two copies would both rewrite `state.json` and the second would silently
//! erase the first one's playtime - which matters now that CaVault can start itself at login.
//!
//! An OS file lock on `<data>/cavault.lock` is held for the life of the process; the OS releases it when the process
//! ends, even after a crash, so there is no stale-lock cleanup.

use std::fs::File;
use std::path::Path;

pub struct Guard(#[allow(dead_code)] File);

/// `Ok(Some(guard))` = we are the only instance. `Ok(None)` = another one already runs. `Err` = locking is not
/// possible here (read-only folder...); the caller should carry on rather than refuse to start.
pub fn acquire(data_dir: &Path) -> Result<Option<Guard>, String> {
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data_dir.join("cavault.lock")).map_err(|e| e.to_string())?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Guard(file))),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_is_refused_until_the_first_exits() {
        let d = std::env::temp_dir().join(format!("cavault-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let first = acquire(&d).unwrap();
        assert!(first.is_some());
        assert!(acquire(&d).unwrap().is_none(), "a second copy must not start");
        drop(first);
        // Free again once the first one is gone. A child process forked by a concurrently running test can hold a copy
        // of the descriptor for a moment before it execs, so allow the lock a short time to become free.
        let freed = (0..60).any(|_| {
            let ok = acquire(&d).unwrap().is_some();
            if !ok {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            ok
        });
        assert!(freed, "lock never became free after the first instance exited");
        let _ = std::fs::remove_dir_all(&d);
    }
}
