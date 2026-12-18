use crate::worker::{WorkerMessage, WsgiRequest, WsgiWorker};
use crossfire::oneshot;
use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use vetis::{Request, Response, VetisResult, errors::VetisError};

/// The process-wide set of WSGI worker pools, indexed by application directory and target.
pub(crate) static WORKER_POOLS: OnceLock<Mutex<HashMapKeyedPools>> = OnceLock::new();

type HashMapKeyedPools = std::collections::HashMap<(String, String), Arc<WsgiWorkerPool>>;

pub(crate) struct WsgiWorkerPool {
    workers: Vec<mpsc::Sender<WorkerMessage>>,
    next_worker: AtomicUsize,
}

impl WsgiWorkerPool {
    fn new(directory: String, target: String) -> VetisResult<Self> {
        let count = thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .max(1);
        let mut workers = Vec::with_capacity(count);

        for _ in 0..count {
            let worker = WsgiWorker::new(directory.clone(), target.clone())?;
            let (sender, receiver) = mpsc::channel::<WorkerMessage>();
            thread::Builder::new()
                .name("vetis-wsgi-worker".to_string())
                .spawn(move || {
                    let worker = worker;
                    while let Ok(message) = receiver.recv() {
                        let result = worker.handle(message.request);
                        let _ = message
                            .response
                            .send(result);
                    }
                })
                .map_err(|error| VetisError::hook(error.to_string()))?;
            workers.push(sender);
        }

        Ok(Self { workers, next_worker: AtomicUsize::new(0) })
    }

    pub(crate) async fn handle(&self, request: &Request) -> VetisResult<Response> {
        let request = WsgiRequest {
            method: request
                .method()
                .as_str()
                .to_string(),
            path: request
                .uri()
                .path()
                .to_string(),
            query_string: request
                .uri()
                .query()
                .unwrap_or_default()
                .to_string(),
            content_type: request
                .headers()
                .get(http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("application/json")
                .to_string(),
            content_length: request
                .headers()
                .get(http::header::CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("0")
                .to_string(),
        };

        let index = self
            .next_worker
            .fetch_add(1, Ordering::Relaxed)
            % self.workers.len();
        let (sender, receiver) = oneshot::oneshot::<VetisResult<Response>>();
        self.workers[index]
            .send(WorkerMessage { request, response: sender })
            .map_err(|error| VetisError::hook(error.to_string()))?;
        receiver
            .await
            .map_err(|error| VetisError::hook(error.to_string()))?
    }
}

/// Register a pool for an application if it has not already been initialized.
pub(crate) fn register_pool(directory: String, target: String) -> VetisResult<()> {
    let pools = WORKER_POOLS.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    let mut pools = pools
        .lock()
        .map_err(|error| VetisError::hook(error.to_string()))?;
    let key = (directory.clone(), target.clone());
    if let std::collections::hash_map::Entry::Vacant(e) = pools.entry(key) {
        e.insert(Arc::new(WsgiWorkerPool::new(directory, target)?));
    }
    Ok(())
}
