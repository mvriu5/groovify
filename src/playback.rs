//! Wiedergabe: steuert Connect-Geräte über die Web-API und den lokalen Soloist.

use std::sync::Arc;

use tokio::sync::{mpsc::UnboundedReceiver, watch};

use crate::{
    backend::{Account, Events},
    model::{Command, Settings},
};

pub async fn run(
    _events: Events,
    mut commands: UnboundedReceiver<Command>,
    _account: watch::Receiver<Option<Arc<Account>>>,
    _settings: watch::Receiver<Settings>,
) {
    while commands.recv().await.is_some() {}
}
