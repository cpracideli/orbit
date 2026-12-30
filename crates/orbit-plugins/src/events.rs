//! The events a plugin with `events:read` may subscribe to: statuses and ids, never content.
//!
//! [`EventHub::publish`] is meant for the UI thread. It does no I/O, never waits for a plugin and
//! costs one atomic load while nobody is subscribed. Each plugin has its own queue of at most
//! [`MAX_QUEUED_EVENTS`]; when it is full the oldest event is dropped and counted, and the count
//! is reported with the next event delivered.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::rpc::Message;

/// Events kept for one plugin that is not reading fast enough.
pub const MAX_QUEUED_EVENTS: usize = 64;
/// The notification that carries an event to a plugin.
pub const EVENT_METHOD: &str = "events.event";

/// What a plugin can subscribe to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EventName {
    #[serde(rename = "agent.status")]
    AgentStatus,
    #[serde(rename = "terminal.closed")]
    TerminalClosed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Idle,
    Running,
    WaitingInput,
    Exited,
}

/// One event. There is deliberately no field that could carry terminal or prompt content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "event")]
pub enum PluginEvent {
    #[serde(rename = "agent.status")]
    AgentStatus {
        terminal: String,
        status: AgentState,
    },
    #[serde(rename = "terminal.closed")]
    TerminalClosed { terminal: String },
}

impl PluginEvent {
    pub fn name(&self) -> EventName {
        match self {
            Self::AgentStatus { .. } => EventName::AgentStatus,
            Self::TerminalClosed { .. } => EventName::TerminalClosed,
        }
    }
}

/// An event taken from a queue, with how many were dropped before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub event: PluginEvent,
    pub dropped: u64,
}

impl Delivery {
    /// The notification sent to the plugin.
    pub fn message(&self) -> Message {
        let mut params = json!(self.event);
        params["dropped"] = json!(self.dropped);
        Message::Notification {
            method: EVENT_METHOD.into(),
            params: Some(params),
        }
    }
}

#[derive(Default)]
struct Queue {
    names: BTreeSet<EventName>,
    events: VecDeque<PluginEvent>,
    dropped: u64,
}

/// The subscriptions and queues of all plugins, by plugin id. Whoever subscribes a plugin must
/// check its approval first.
#[derive(Default)]
pub struct EventHub {
    /// Whether `queues` has any entry, so that publishing is free otherwise.
    subscribed: AtomicBool,
    queues: Mutex<BTreeMap<String, Queue>>,
}

impl EventHub {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Queue>> {
        self.queues.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn has_subscribers(&self) -> bool {
        self.subscribed.load(Ordering::Acquire)
    }

    /// Adds subscriptions and returns all of the plugin's.
    pub fn subscribe(&self, plugin: &str, names: &[EventName]) -> Vec<EventName> {
        let mut queues = self.lock();
        let queue = queues.entry(plugin.to_string()).or_default();
        queue.names.extend(names);
        let all = queue.names.iter().copied().collect();
        queues.retain(|_, q| !q.names.is_empty());
        self.subscribed.store(!queues.is_empty(), Ordering::Release);
        all
    }

    /// Removes subscriptions, with their queued events, and returns what is left.
    pub fn unsubscribe(&self, plugin: &str, names: &[EventName]) -> Vec<EventName> {
        let mut queues = self.lock();
        let Some(queue) = queues.get_mut(plugin) else {
            return Vec::new();
        };
        queue.names.retain(|n| !names.contains(n));
        queue.events.retain(|e| !names.contains(&e.name()));
        let left = queue.names.iter().copied().collect();
        queues.retain(|_, q| !q.names.is_empty());
        self.subscribed.store(!queues.is_empty(), Ordering::Release);
        left
    }

    /// Forgets everything about a plugin.
    pub fn remove(&self, plugin: &str) {
        let mut queues = self.lock();
        queues.remove(plugin);
        self.subscribed.store(!queues.is_empty(), Ordering::Release);
    }

    pub fn publish(&self, event: PluginEvent) {
        if !self.has_subscribers() {
            return;
        }
        let name = event.name();
        for queue in self.lock().values_mut() {
            if !queue.names.contains(&name) {
                continue;
            }
            if queue.events.len() >= MAX_QUEUED_EVENTS {
                queue.events.pop_front();
                queue.dropped = queue.dropped.saturating_add(1);
            }
            queue.events.push_back(event.clone());
        }
    }

    /// The plugins with events waiting.
    pub fn waiting(&self) -> Vec<String> {
        if !self.has_subscribers() {
            return Vec::new();
        }
        self.lock()
            .iter()
            .filter(|(_, q)| !q.events.is_empty())
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Takes the oldest event of a plugin.
    pub fn take(&self, plugin: &str) -> Option<Delivery> {
        let mut queues = self.lock();
        let queue = queues.get_mut(plugin)?;
        let event = queue.events.pop_front()?;
        Some(Delivery {
            event,
            dropped: std::mem::take(&mut queue.dropped),
        })
    }

    /// Returns a delivery that could not be sent. It counts as dropped if the queue filled up
    /// meanwhile, as it is then the oldest.
    pub fn put_back(&self, plugin: &str, delivery: Delivery) {
        let mut queues = self.lock();
        let Some(queue) = queues.get_mut(plugin) else {
            return;
        };
        if !queue.names.contains(&delivery.event.name()) {
            return;
        }
        queue.dropped = queue.dropped.saturating_add(delivery.dropped);
        if queue.events.len() >= MAX_QUEUED_EVENTS {
            queue.dropped = queue.dropped.saturating_add(1);
        } else {
            queue.events.push_front(delivery.event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(n: usize) -> PluginEvent {
        PluginEvent::TerminalClosed {
            terminal: n.to_string(),
        }
    }

    #[test]
    fn only_subscribers_get_the_events_they_asked_for() {
        let hub = EventHub::default();
        hub.publish(closed(0));
        assert!(!hub.has_subscribers());
        hub.subscribe("a", &[EventName::TerminalClosed]);
        hub.subscribe("b", &[EventName::AgentStatus]);
        hub.publish(closed(1));
        assert_eq!(hub.waiting(), ["a"]);
        assert_eq!(hub.take("a").unwrap().event, closed(1));
        assert_eq!(hub.take("a"), None);
        assert_eq!(hub.take("b"), None);
    }

    #[test]
    fn a_full_queue_drops_the_oldest_and_counts_it() {
        let hub = EventHub::default();
        hub.subscribe("a", &[EventName::TerminalClosed]);
        for n in 0..MAX_QUEUED_EVENTS + 3 {
            hub.publish(closed(n));
        }
        let first = hub.take("a").unwrap();
        assert_eq!((first.event.clone(), first.dropped), (closed(3), 3));
        // Put back into a queue that filled up again: it is the oldest, so it goes.
        hub.publish(closed(1000));
        hub.put_back("a", first);
        let next = hub.take("a").unwrap();
        assert_eq!((next.event, next.dropped), (closed(4), 4));
        let mut left = 0;
        while let Some(delivery) = hub.take("a") {
            assert_eq!(delivery.dropped, 0);
            left += 1;
        }
        assert_eq!(left, MAX_QUEUED_EVENTS - 1);
    }

    #[test]
    fn unsubscribing_drops_queued_events() {
        let hub = EventHub::default();
        hub.subscribe("a", &[EventName::TerminalClosed, EventName::AgentStatus]);
        hub.publish(closed(1));
        let left = hub.unsubscribe("a", &[EventName::TerminalClosed]);
        assert_eq!(left, [EventName::AgentStatus]);
        assert!(hub.waiting().is_empty());
        hub.remove("a");
        assert!(!hub.has_subscribers());
    }

    #[test]
    fn the_notification_carries_only_the_name_ids_and_status() {
        let delivery = Delivery {
            event: PluginEvent::AgentStatus {
                terminal: "ab12".into(),
                status: AgentState::WaitingInput,
            },
            dropped: 0,
        };
        let Message::Notification { method, params } = delivery.message() else {
            panic!("not a notification");
        };
        assert_eq!(method, EVENT_METHOD);
        assert_eq!(
            params.unwrap(),
            json!({ "event": "agent.status", "terminal": "ab12",
                    "status": "waiting_input", "dropped": 0 })
        );
    }

    #[test]
    fn concurrent_publish_and_take_keep_queue_bounded_and_dropped_accurate() {
        use std::sync::Arc;
        use std::thread;

        let hub = Arc::new(EventHub::default());
        hub.subscribe("a", &[EventName::TerminalClosed]);

        let publishers = 4usize;
        let per_publisher = 500usize;
        let total = (publishers * per_publisher) as u64;

        let mut handles = Vec::new();
        for p in 0..publishers {
            let hub = Arc::clone(&hub);
            handles.push(thread::spawn(move || {
                for i in 0..per_publisher {
                    hub.publish(closed(p * per_publisher + i));
                }
            }));
        }

        let mut received = 0u64;
        let mut dropped = 0u64;
        let mut put_back_every = 0u64;
        for h in handles {
            while let Some(d) = hub.take("a") {
                put_back_every += 1;
                if put_back_every % 7 == 1 {
                    hub.put_back("a", d);
                    continue;
                }
                received += 1;
                dropped += d.dropped;
            }
            h.join().unwrap();
        }
        while let Some(d) = hub.take("a") {
            received += 1;
            dropped += d.dropped;
        }
        assert_eq!(received + dropped, total);
        assert!(received > 0);
    }
}
