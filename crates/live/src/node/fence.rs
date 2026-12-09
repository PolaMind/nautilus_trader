// -------------------------------------------------------------------------------------------------
//  Copyright (C) 2015-2026 Nautech Systems Pty Ltd. All rights reserved.
//  https://nautechsystems.io
//
//  Licensed under the GNU Lesser General Public License Version 3.0 (the "License");
//  You may not use this file except in compliance with the License.
//  You may obtain a copy of the License at https://www.gnu.org/licenses/lgpl-3.0.en.html
//
//  Unless required by applicable law or agreed to in writing, software
//  distributed under the License is distributed on an "AS IS" BASIS,
//  WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//  See the License for the specific language governing permissions and
//  limitations under the License.
// -------------------------------------------------------------------------------------------------

//! Hosted Sandbox publication fence: reuse the original native FIFO.
//! Data and socket event admission share the grant lock. Every message still
//! enters its original queue, even when the fence fails.

use std::{
    thread::{self, ThreadId},
    time::Duration,
};

use nautilus_common::{
    live::{dispatch::DispatchMessage, dst::time::Instant, sender::DispatchIngress},
    messages::{DataEvent, SystemEvent, system::SocketState},
    signal::Signal,
};
use nautilus_model::data::Data;
use parking_lot::Mutex;
use ustr::Ustr;
use tokio::sync::{
    Notify,
    mpsc::{UnboundedSender, error::SendError},
};

#[derive(Debug)]
struct Lease {
    token: u64,
    deadline: Instant,
    max_events: usize,
    queued: usize,
    abort_signal: String,
    active: bool,
}

#[derive(Debug, Default)]
struct FenceState {
    owner: Option<ThreadId>,
    last_token: u64,
    lease: Option<Lease>,
    failure: Option<&'static str>,
}

impl FenceState {
    fn check_owner(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.owner == Some(thread::current().id()),
            "DATA_FENCE_UNSUPPORTED_OWNER"
        );
        Ok(())
    }

    fn fail(&mut self, reason: &'static str) -> bool {
        if self.lease.take().is_none() {
            return false;
        }
        self.failure = Some(reason);
        true
    }

    fn expire(&mut self, now: Instant) -> bool {
        if self.lease.as_ref().is_some_and(|lease| now >= lease.deadline) {
            self.fail("DATA_FENCE_TIMEOUT")
        } else {
            false
        }
    }

    fn lease(&self, token: u64) -> anyhow::Result<&Lease> {
        if let Some(reason) = self.failure {
            anyhow::bail!("{reason}");
        }
        self.lease
            .as_ref()
            .filter(|lease| lease.token == token)
            .ok_or_else(|| anyhow::anyhow!("DATA_FENCE_STALE_TOKEN"))
    }
}

#[derive(Debug)]
pub(super) struct FencePoll {
    pub(super) active: bool,
    pub(super) deadline: Option<Instant>,
}

#[derive(Debug, Default)]
pub(crate) struct DataPublicationFence {
    state: Mutex<FenceState>,
    changed: Notify,
}

impl DataPublicationFence {
    pub(super) fn enable(&self) {
        self.state.lock().owner = Some(thread::current().id());
    }

    pub(super) fn request(
        &self,
        max_events: usize,
        timeout_ms: u64,
        abort_signal: &str,
    ) -> anyhow::Result<u64> {
        anyhow::ensure!(
            (1..=100_000).contains(&max_events)
                && (1..=30_000).contains(&timeout_ms)
                && !abort_signal.is_empty(),
            "DATA_FENCE_INVALID_LIMITS"
        );
        let mut state = self.state.lock();
        state.check_owner()?;
        if let Some(reason) = state.failure {
            anyhow::bail!("{reason}");
        }
        anyhow::ensure!(state.lease.is_none(), "DATA_FENCE_BUSY");
        let token = state
            .last_token
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("DATA_FENCE_TOKEN_EXHAUSTED"))?;
        state.last_token = token;
        state.lease = Some(Lease {
            token,
            deadline: Instant::now() + Duration::from_millis(timeout_ms),
            max_events,
            queued: 0,
            abort_signal: abort_signal.to_string(),
            active: false,
        });
        self.changed.notify_one();
        Ok(token)
    }

    pub(super) fn status(&self, token: u64) -> anyhow::Result<(bool, usize)> {
        let mut state = self.state.lock();
        state.check_owner()?;
        if state.expire(Instant::now()) {
            self.changed.notify_one();
        }
        let lease = state.lease(token)?;
        Ok((lease.active, lease.queued))
    }

    // The token travels on the existing native order tags, not a second
    // command or a Python-only check. A tagged single submit is admitted at
    // the runner boundary. Synchronous zero-latency execution then runs on
    // that owner thread before another DataEvent can be dispatched.
    pub(super) fn authorize_submit(
        &self,
        tags: Option<&[Ustr]>,
        running: bool,
    ) -> anyhow::Result<()> {
        let mut tokens = tags
            .iter()
            .copied()
            .flatten()
            .filter_map(|tag| tag.as_str().strip_prefix("NAUTILUS_DATA_FENCE="));
        let Some(raw) = tokens.next() else {
            return Ok(());
        };
        anyhow::ensure!(running, "DATA_FENCE_NODE_NOT_RUNNING");
        anyhow::ensure!(tokens.next().is_none(), "DATA_FENCE_DUPLICATE_TOKEN");
        let token = raw
            .parse::<u64>()
            .map_err(|_| anyhow::anyhow!("DATA_FENCE_INVALID_TOKEN"))?;
        anyhow::ensure!(self.status(token)?.0, "DATA_FENCE_NOT_GRANTED");
        Ok(())
    }

    pub(super) fn release(&self, token: u64) -> anyhow::Result<()> {
        let mut state = self.state.lock();
        state.check_owner()?;
        if state.expire(Instant::now()) {
            self.changed.notify_one();
        }
        anyhow::ensure!(state.lease(token)?.active, "DATA_FENCE_NOT_GRANTED");
        state.lease = None;
        self.changed.notify_one();
        Ok(())
    }

    pub(super) fn abort(&self, token: u64) -> anyhow::Result<()> {
        let mut state = self.state.lock();
        state.check_owner()?;
        if state.failure.is_some() && token == state.last_token {
            return Ok(());
        }
        state.lease(token)?;
        state.fail("DATA_FENCE_ABORTED");
        self.changed.notify_one();
        Ok(())
    }

    pub(super) fn fail(&self, reason: &'static str) {
        if self.state.lock().fail(reason) {
            self.changed.notify_one();
        }
    }

    pub(super) async fn changed(&self) {
        self.changed.notified().await;
    }

    pub(super) fn poll(&self, running: bool, can_grant: impl FnOnce() -> bool) -> FencePoll {
        let mut state = self.state.lock();
        if !running {
            state.fail("DATA_FENCE_NODE_STOPPED");
        } else {
            state.expire(Instant::now());
        }
        if let Some(lease) = &mut state.lease {
            // Enqueue holds the same lock as the empty-queue check.
            if !lease.active && can_grant() {
                lease.active = true;
            }
            FencePoll {
                active: lease.active,
                deadline: Some(lease.deadline),
            }
        } else {
            FencePoll {
                active: false,
                deadline: None,
            }
        }
    }
}

impl DispatchIngress<DataEvent> for DataPublicationFence {
    fn send(
        &self,
        message: DataEvent,
        sender: &UnboundedSender<DispatchMessage<DataEvent>>,
        owner: ThreadId,
    ) -> Result<(), SendError<DispatchMessage<DataEvent>>> {
        let mut state = self.state.lock();
        let mut changed = state.expire(Instant::now());
        if let Some(lease) = &mut state.lease {
            let invalidation = matches!(&message, DataEvent::Data(Data::Custom(custom))
                if custom.data.as_any().downcast_ref::<Signal>()
                    .is_some_and(|signal| signal.name.as_str() == lease.abort_signal.as_str()));
            if invalidation {
                changed |= state.fail("DATA_FENCE_INVALIDATED");
            } else if lease.active {
                if lease.queued >= lease.max_events {
                    changed |= state.fail("DATA_FENCE_OVERFLOW");
                } else {
                    lease.queued += 1;
                }
            }
        }
        let result = sender.send(DispatchMessage::new(message, owner));
        if result.is_err() {
            changed |= state.fail("DATA_FENCE_CHANNEL_CLOSED");
        }
        if changed {
            self.changed.notify_one();
        }
        result
    }
}

impl DispatchIngress<SystemEvent> for DataPublicationFence {
    fn send(
        &self,
        message: SystemEvent,
        sender: &UnboundedSender<DispatchMessage<SystemEvent>>,
        owner: ThreadId,
    ) -> Result<(), SendError<DispatchMessage<SystemEvent>>> {
        let mut state = self.state.lock();
        let mut changed = state.expire(Instant::now());
        if matches!(message, SystemEvent::SocketState(change)
            if change.state == SocketState::Disconnected)
        {
            changed |= state.fail("DATA_FENCE_DISCONNECTED");
        }
        let result = sender.send(DispatchMessage::new(message, owner));
        if result.is_err() {
            changed |= state.fail("DATA_FENCE_CHANNEL_CLOSED");
        }
        if changed {
            self.changed.notify_one();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nautilus_common::live::sender::DispatchSender;
    use nautilus_core::UnixNanos;
    use nautilus_model::{
        data::{CustomData, DataType},
        identifiers::ClientId,
    };
    use ustr::Ustr;

    use super::*;

    fn data(name: &str) -> DataEvent {
        let signal = Signal::new(
            Ustr::from(name),
            name.to_string(),
            UnixNanos::default(),
            UnixNanos::default(),
        );
        DataEvent::Data(Data::Custom(CustomData::new(
            Arc::new(signal),
            DataType::new("SignalFenceWitness", None, None),
        )))
    }

    fn name(event: DispatchMessage<DataEvent>) -> String {
        event.dispatch(|event| {
            let DataEvent::Data(Data::Custom(custom)) = event else {
                panic!("expected signal");
            };
            custom.data.as_any().downcast_ref::<Signal>().unwrap().value.clone()
        })
    }

    #[test]
    fn data_fence_submit_requires_current_grant() {
        let fence = DataPublicationFence::default();
        fence.enable();
        let token = fence.request(2, 5_000, "invalid").unwrap();
        let tag = Ustr::from(&format!("NAUTILUS_DATA_FENCE={token}"));
        assert!(fence.authorize_submit(Some(&[tag]), true).is_err());
        assert!(fence.poll(true, || true).active);
        assert!(fence.authorize_submit(Some(&[tag]), true).is_ok());
        assert!(fence.authorize_submit(Some(&[tag, tag]), true).is_err());
        assert!(fence.authorize_submit(Some(&[tag]), false).is_err());
        fence.release(token).unwrap();
        assert!(fence.authorize_submit(Some(&[tag]), true).is_err());
        let next = fence.request(2, 5_000, "invalid").unwrap();
        assert!(fence.poll(true, || true).active);
        assert!(fence.authorize_submit(Some(&[tag]), true).is_err());
        let current = Ustr::from(&format!("NAUTILUS_DATA_FENCE={next}"));
        fence.fail("DATA_FENCE_INVALIDATED");
        assert!(fence.authorize_submit(Some(&[current]), true).is_err());
        assert!(fence.authorize_submit(None, true).is_ok());
    }

    #[test]
    fn data_fence_grants_only_after_drain_and_releases_original_fifo() {
        let fence = Arc::new(DataPublicationFence::default());
        fence.enable();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sender = DispatchSender::with_ingress(tx, fence.clone());
        sender.send(data("before")).unwrap();
        let token = fence.request(2, 5_000, "invalid").unwrap();
        assert!(!fence.poll(true, || rx.is_empty()).active);
        assert_eq!(fence.status(token).unwrap(), (false, 0));
        assert_eq!(name(rx.try_recv().unwrap()), "before");
        assert!(fence.poll(true, || rx.is_empty()).active);
        sender.send(data("first")).unwrap();
        sender.clone().send(data("second")).unwrap();
        assert_eq!(fence.status(token).unwrap(), (true, 2));
        assert_eq!(rx.len(), 2);
        fence.release(token).unwrap();
        assert!(!fence.poll(true, || rx.is_empty()).active);
        assert_eq!(name(rx.try_recv().unwrap()), "first");
        assert_eq!(name(rx.try_recv().unwrap()), "second");
        assert!(fence.status(token).is_err());
    }

    #[test]
    fn data_fence_overflow_preserves_events_and_poisons_owner() {
        let fence = Arc::new(DataPublicationFence::default());
        fence.enable();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sender = DispatchSender::with_ingress(tx, fence.clone());
        let token = fence.request(1, 5_000, "invalid").unwrap();
        assert!(fence.poll(true, || rx.is_empty()).active);
        sender.send(data("first")).unwrap();
        sender.send(data("overflow")).unwrap();
        assert_eq!(
            fence.status(token).unwrap_err().to_string(),
            "DATA_FENCE_OVERFLOW"
        );
        assert_eq!(name(rx.try_recv().unwrap()), "first");
        assert_eq!(name(rx.try_recv().unwrap()), "overflow");
        assert!(fence.request(1, 5_000, "invalid").is_err());
        fence.abort(token).unwrap();
    }

    #[test]
    fn data_fence_invalidation_fails_before_dispatch() {
        let fence = Arc::new(DataPublicationFence::default());
        fence.enable();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sender = DispatchSender::with_ingress(tx, fence.clone());
        let token = fence.request(2, 5_000, "invalid").unwrap();
        assert!(fence.poll(true, || rx.is_empty()).active);
        thread::spawn(move || sender.send(data("invalid")).unwrap())
            .join()
            .unwrap();
        assert_eq!(
            fence.status(token).unwrap_err().to_string(),
            "DATA_FENCE_INVALIDATED"
        );
        assert_eq!(name(rx.try_recv().unwrap()), "invalid");
    }

    #[test]
    fn data_fence_disconnect_timeout_and_owner_checks() {
        let fence = Arc::new(DataPublicationFence::default());
        assert!(fence.request(1, 5_000, "invalid").is_err());
        fence.enable();
        assert!(fence.request(0, 5_000, "invalid").is_err());
        let token = fence.request(1, 5_000, "invalid").unwrap();
        assert!(fence.poll(true, || true).active);
        let other = fence.clone();
        assert!(
            thread::spawn(move || other.release(token))
                .join()
                .unwrap()
                .is_err()
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sender = DispatchSender::with_ingress(tx, fence.clone());
        sender.send(SystemEvent::SocketState(
            nautilus_common::messages::system::SocketStateChange::new(
                ClientId::from("FEED"), None, Ustr::from("data"), SocketState::Disconnected,
            ),
        )).unwrap();
        assert_eq!(
            fence.status(token).unwrap_err().to_string(),
            "DATA_FENCE_DISCONNECTED"
        );
        assert!(rx.try_recv().is_ok());

        let fence = DataPublicationFence::default();
        fence.enable();
        let token = fence.request(1, 5_000, "invalid").unwrap();
        fence.state.lock().lease.as_mut().unwrap().deadline = Instant::now();
        assert_eq!(
            fence.status(token).unwrap_err().to_string(),
            "DATA_FENCE_TIMEOUT"
        );
        assert!(!fence.poll(true, || true).active);
    }
}
