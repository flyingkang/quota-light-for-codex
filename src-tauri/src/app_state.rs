use std::sync::Arc;

use tokio::sync::{mpsc, RwLock};

use crate::domain::{DashboardState, Settings};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorCommand {
    Refresh,
    Reconnect,
}

#[derive(Clone)]
pub struct AppRuntime {
    pub dashboard: Arc<RwLock<DashboardState>>,
    pub settings: Arc<RwLock<Settings>>,
    pub refresh_tx: mpsc::Sender<MonitorCommand>,
}

impl AppRuntime {
    pub fn new(settings: Settings) -> (Self, mpsc::Receiver<MonitorCommand>) {
        let (refresh_tx, refresh_rx) = mpsc::channel(4);
        (
            Self {
                dashboard: Arc::new(RwLock::new(DashboardState::default())),
                settings: Arc::new(RwLock::new(settings)),
                refresh_tx,
            },
            refresh_rx,
        )
    }

    pub fn request_refresh(&self) -> Result<(), String> {
        match self.refresh_tx.try_send(MonitorCommand::Refresh) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => Err("额度监控任务当前不可用".into()),
        }
    }

    pub async fn request_reconnect(&self) -> Result<(), String> {
        self.refresh_tx
            .send(MonitorCommand::Reconnect)
            .await
            .map_err(|_| "额度监控任务当前不可用".to_string())
    }
}
