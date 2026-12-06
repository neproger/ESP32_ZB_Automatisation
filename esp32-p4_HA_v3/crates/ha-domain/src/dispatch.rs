use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone)]
pub(crate) struct Subscription {
    pub(crate) filter: Filter,
    pub(crate) sender: std::sync::mpsc::SyncSender<Fact>,
    pub(crate) dropped: Arc<AtomicU32>,
}

pub(crate) struct DispatchSignal {
    pub(crate) pending: StdMutex<bool>,
    pub(crate) wake: Condvar,
}

impl DispatchSignal {
    pub(crate) fn notify(&self) {
        *self.pending.lock().unwrap() = true;
        self.wake.notify_one();
    }
}

/// Wake handle for the separate Dispatcher task.
#[derive(Clone)]
pub struct DispatchHandle {
    signal: Arc<DispatchSignal>,
}

impl DispatchHandle {
    pub fn wait(&self) {
        let mut pending = self.signal.pending.lock().unwrap();
        while !*pending {
            pending = self.signal.wake.wait(pending).unwrap();
        }
        *pending = false;
    }
}

impl Domain {
    pub fn dispatch_handle(&self) -> DispatchHandle {
        DispatchHandle {
            signal: Arc::clone(&self.dispatch),
        }
    }

    /// V2 subscriber inbox: the dispatcher only performs a non-blocking send.
    /// The receiver belongs to the subscriber task; a full channel is a local
    /// loss and never blocks Domain or the producer.
    pub fn subscribe_channel(&mut self, filter: Filter, sender: std::sync::mpsc::SyncSender<Fact>) {
        self.subscriptions.push(Subscription {
            filter,
            sender,
            dropped: Arc::new(AtomicU32::new(0)),
        });
    }

    /// Copies the facts since the last call and the current subscribers.
    /// The caller must release the Domain lock before `deliver`.
    pub(crate) fn dispatch_batch(&mut self) -> (Vec<Fact>, Vec<Subscription>) {
        let newest = match self.journal.newest_seq() {
            Ok(newest) => newest,
            Err(_) => return (Vec::new(), Vec::new()),
        };
        let oldest = self
            .journal
            .oldest_seq()
            .expect("non-empty journal has oldest");
        if self.cursor < oldest {
            // Facts were evicted before delivery; record it instead of hiding it.
            self.gaps += 1;
            self.cursor = oldest;
        }
        let mut facts = Vec::new();
        while self.cursor <= newest {
            let fact = match self.journal.get(self.cursor) {
                Ok(fact) => fact,
                Err(_) => break,
            };
            facts.push(fact);
            self.cursor += 1;
        }
        (facts, self.subscriptions.clone())
    }

    /// Delivers one batch outside the Domain lock. Returns the number of
    /// subscriber hand-offs accepted by their inboxes.
    pub(crate) fn deliver(facts: &[Fact], subscriptions: &[Subscription]) -> usize {
        let mut delivered = 0;
        for fact in facts {
            for subscription in subscriptions {
                if !subscription.filter.matches(fact) {
                    continue;
                }
                if subscription.sender.try_send(*fact).is_ok() {
                    delivered += 1;
                } else {
                    subscription.dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        delivered
    }

    /// Test-only convenience used by Domain-level tests.
    pub fn dispatch_once(&mut self) -> usize {
        let (facts, subscriptions) = self.dispatch_batch();
        Self::deliver(&facts, &subscriptions)
    }

    /// Journal gaps since boot (events evicted before dispatch).
    pub fn gaps(&self) -> u32 {
        self.gaps
    }

    /// Facts lost because the journal ring rejected an append (u64 overflow only).
    pub fn dropped_facts(&self) -> u64 {
        self.dropped_facts
    }

    /// Facts rejected by full subscriber inboxes since boot.
    pub fn subscriber_drops(&self) -> u64 {
        self.subscriptions
            .iter()
            .map(|subscription| u64::from(subscription.dropped.load(Ordering::Relaxed)))
            .sum()
    }
}
