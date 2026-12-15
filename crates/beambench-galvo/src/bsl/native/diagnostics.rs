//! Read-only sample of successful transfers on one opted-in job thread.
//! The observer never waits on the report reader or opens a device.
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::SystemTime,
};

#[derive(Clone)]
pub struct Sample {
    pub at: SystemTime,
    pub sent: bool,
    pub list: bool,
    pub size: usize,
    pub prefix: [u8; 48],
}
#[derive(Clone)]
pub struct Observer(Arc<Mutex<VecDeque<Sample>>>);
impl Default for Observer {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(VecDeque::with_capacity(192))))
    }
}
thread_local! {static CURRENT:RefCell<Option<Observer>>=const {RefCell::new(None)};}
pub fn current() -> Option<Observer> {
    CURRENT.with(|v| v.borrow().clone())
}
pub struct Guard(Option<Observer>, std::marker::PhantomData<std::rc::Rc<()>>);
impl Drop for Guard {
    fn drop(&mut self) {
        CURRENT.with(|v| v.replace(self.0.take()));
    }
}
pub fn scope(observer: Option<Observer>) -> Guard {
    Guard(
        CURRENT.with(|v| v.replace(observer)),
        std::marker::PhantomData,
    )
}
impl Observer {
    pub fn samples(&self) -> Vec<Sample> {
        self.0
            .lock()
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default()
    }
}
pub(super) fn observe(sent: bool, list: bool, data: &[u8]) {
    CURRENT.with(|slot| {
        let Ok(v) = slot.try_borrow() else { return };
        let Some(s) = v.as_ref() else { return };
        let Ok(mut ring) = s.0.try_lock() else { return };
        let size = data.len();
        let mut prefix = [0; 48];
        let n = size.min(prefix.len());
        prefix[..n].copy_from_slice(&data[..n]);
        if ring.len() >= 192 {
            ring.pop_front();
        }
        ring.push_back(Sample {
            at: SystemTime::now(),
            sent,
            list,
            size,
            prefix,
        });
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_use_observer_is_scoped_bounded_and_nonblocking() {
        let tap = Observer::default();
        observe(true, false, &[1]);
        {
            let _guard = scope(Some(tap.clone()));
            let child = current();
            std::thread::spawn(move || {
                observe(false, false, &[2]);
                let _scope = scope(child);
                for _ in 0..195 {
                    observe(true, true, &[5; 504]);
                }
                observe(false, false, &[3]);
            })
            .join()
            .unwrap();
            let _locked = tap.0.lock().unwrap();
            observe(false, false, &[4]);
        }
        observe(true, true, &[6]);
        let samples = tap.samples();
        assert_eq!(samples.len(), 192);
        assert_eq!(samples[0].size, 504);
        assert_eq!(samples[0].prefix, [5; 48]);
        assert_eq!(samples[191].prefix[0], 3);
        assert!(current().is_none());
    }
}
