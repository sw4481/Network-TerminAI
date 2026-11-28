//! Per-run cancellation flags with a latest-run alias for legacy tab-only callers.
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub(crate) type Flags = Arc<Mutex<HashMap<(String, Option<String>), Arc<AtomicBool>>>>;

pub(crate) struct Registration {
    flags: Flags,
    tab: String,
    run_id: Option<String>,
    flag: Arc<AtomicBool>,
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        Err("Invalid cancellation identifier".into())
    } else {
        Ok(())
    }
}

impl Registration {
    pub(crate) fn register(flags: Flags, tab: &str, run_id: Option<&str>) -> Result<Self, String> {
        validate_id(tab)?;
        if let Some(id) = run_id {
            validate_id(id)?;
        }
        let tab = tab.to_owned();
        let run_id = run_id.map(str::to_owned);
        let key = (tab.clone(), run_id.clone());
        let flag = Arc::new(AtomicBool::new(false));
        {
            let mut map = flags.lock();
            if run_id.is_some() && map.contains_key(&key) {
                return Err("Cancellation run already registered".into());
            }
            map.insert(key, flag.clone());
            map.insert((tab.clone(), None), flag.clone());
        }
        Ok(Self {
            flags,
            tab,
            run_id,
            flag,
        })
    }

    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut map = self.flags.lock();
        for key in [
            (self.tab.clone(), self.run_id.clone()),
            (self.tab.clone(), None),
        ] {
            if map
                .get(&key)
                .is_some_and(|flag| Arc::ptr_eq(flag, &self.flag))
            {
                map.remove(&key);
            }
        }
    }
}

pub(crate) fn request_cancel(
    flags: &Flags,
    tab: &str,
    run_id: Option<&str>,
) -> Result<bool, String> {
    validate_id(tab)?;
    if let Some(id) = run_id {
        validate_id(id)?;
    }
    let map = flags.lock();
    if let Some(flag) = map.get(&(tab.to_owned(), run_id.map(str::to_owned))) {
        flag.store(true, Ordering::Release);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[cfg(test)]
#[path = "chat_cancellation_tests.rs"]
mod tests;
