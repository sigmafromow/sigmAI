use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use sigmai_core::{AppEvent, EventSink, PermissionBroker, PermissionDecision, PermissionRequest};
use std::sync::Arc;
use tokio::sync::oneshot;

/// Asks the user (via a UI dialog) whether the agent may perform an action.
pub struct UiPermissionBroker {
    sink: Arc<dyn EventSink>,
    pending: Mutex<HashMap<String, oneshot::Sender<PermissionDecision>>>,
    always: Mutex<HashSet<String>>,
    auto_approve: AtomicBool,
}

impl UiPermissionBroker {
    pub fn new(sink: Arc<dyn EventSink>, auto_approve: bool) -> Self {
        Self {
            sink,
            pending: Mutex::default(),
            always: Mutex::default(),
            auto_approve: AtomicBool::new(auto_approve),
        }
    }

    pub fn set_auto_approve(&self, v: bool) {
        self.auto_approve.store(v, Ordering::Relaxed);
    }

    pub fn reply(&self, request_id: &str, decision: PermissionDecision) -> bool {
        match self.pending.lock().unwrap().remove(request_id) {
            Some(tx) => tx.send(decision).is_ok(),
            None => false,
        }
    }
}

#[async_trait]
impl PermissionBroker for UiPermissionBroker {
    async fn request(&self, req: PermissionRequest) -> PermissionDecision {
        if self.auto_approve.load(Ordering::Relaxed) || self.always.lock().unwrap().contains(&req.kind) {
            return PermissionDecision::Approve;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id.clone(), tx);
        self.sink.emit(AppEvent::PermissionRequested {
            request_id: id.clone(),
            conversation_id: req.conversation_id.clone(),
            kind: req.kind.clone(),
            summary: req.summary.clone(),
            details: req.details.clone(),
        });
        let decision = match tokio::time::timeout(Duration::from_secs(600), rx).await {
            Ok(Ok(d)) => d,
            _ => {
                self.pending.lock().unwrap().remove(&id);
                PermissionDecision::Deny
            }
        };
        if decision == PermissionDecision::ApproveAlways {
            self.always.lock().unwrap().insert(req.kind);
        }
        decision
    }
}
