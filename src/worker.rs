use crate::callback::StartResponse;
use crossfire::oneshot;
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use pyo3::{
    Py, PyAny, PyErr, PyResult, Python, intern,
    types::{PyAnyMethods, PyDict, PyDictMethods, PyIterator, PyModule, PyModuleMethods},
};
use std::{
    ffi::CString,
    fs,
    path::Path,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use tracing::error;
use vetis::{Request, Response, VetisResult, errors::VetisError};

/// The process-wide set of WSGI worker pools, indexed by application directory and target.
static WORKER_POOLS: OnceLock<Mutex<HashMapKeyedPools>> = OnceLock::new();

type HashMapKeyedPools = std::collections::HashMap<(String, String), Arc<WsgiWorkerPool>>;

struct WsgiRequest {
    method: String,
    path: String,
    query_string: String,
    content_type: String,
    content_length: String,
}

struct WorkerMessage {
    request: WsgiRequest,
    response: oneshot::TxOneshot<VetisResult<Response>>,
}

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
                        let _ = message.response.send(result);
                    }
                })
                .map_err(|error| VetisError::hook(error.to_string()))?;
            workers.push(sender);
        }

        Ok(Self { workers, next_worker: AtomicUsize::new(0) })
    }

    async fn handle(&self, request: &Request) -> VetisResult<Response> {
        let request = WsgiRequest {
            method: request.method().as_str().to_string(),
            path: request.uri().path().to_string(),
            query_string: request.uri().query().unwrap_or_default().to_string(),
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

        let index = self.next_worker.fetch_add(1, Ordering::Relaxed) % self.workers.len();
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
    if !pools.contains_key(&key) {
        pools.insert(key, Arc::new(WsgiWorkerPool::new(directory, target)?));
    }
    Ok(())
}

/// Send a request to an available worker in the registered application pool.
pub(crate) async fn handle(
    directory: &str,
    target: &str,
    request: &Request,
) -> VetisResult<Response> {
    let pool = {
        let pools = WORKER_POOLS
            .get()
            .ok_or_else(|| VetisError::hook("WSGI worker pools have not been initialized"))?;
        let pools = pools
            .lock()
            .map_err(|error| VetisError::hook(error.to_string()))?;
        pools
            .get(&(directory.to_string(), target.to_string()))
            .cloned()
            .ok_or_else(|| VetisError::hook("WSGI worker pool is not registered"))?
    };
    pool.handle(request).await
}

/// WSGI worker
struct WsgiWorker {
    func: Py<PyAny>,
    env: Py<PyDict>,
}

impl WsgiWorker {
    /// Create a new WSGI worker
    fn new(directory: String, target: String) -> VetisResult<WsgiWorker> {
        let (module, app) = target
            .split_once(':')
            .ok_or_else(|| VetisError::hook("WSGI target must have the form module:application"))?;
        if module.is_empty() || app.is_empty() {
            return Err(VetisError::hook(
                "WSGI target must have a non-empty module and application",
            ));
        }

        let code = fs::read_to_string(Path::new(&directory).join(format!("{module}.py")))
            .map_err(|error| {
                error!("Failed to read WSGI script: {error}");
                VetisError::hook(error.to_string())
            })?;
        let code = CString::new(code).map_err(|error| {
            error!("Failed to initialize WSGI script: {error}");
            VetisError::hook(error.to_string())
        })?;

        let app = Python::attach(|py| -> PyResult<(Py<PyAny>, Py<PyDict>)> {
            let script_module = PyModule::from_code(py, &code, c"main.py", c"main")?;
            script_module.add_class::<StartResponse>()?;
            let app = script_module.getattr(app)?;

            let environ = PyDict::new(py);
            environ.set_item(intern!(py, "wsgi.version"), [1, 0])?;
            environ.set_item(intern!(py, "wsgi.multithread"), false)?;
            environ.set_item(intern!(py, "wsgi.multiprocess"), false)?;
            environ.set_item(intern!(py, "wsgi.run_once"), false)?;
            environ.set_item(intern!(py, "SERVER_NAME"), "localhost")?;
            environ.set_item(intern!(py, "SERVER_PORT"), "8080")?;
            environ.set_item(intern!(py, "SERVER_PROTOCOL"), "HTTP/1.1")?;
            environ.set_item(intern!(py, "SERVER_SOFTWARE"), "Vetis")?;
            Ok((app.unbind(), environ.unbind()))
        })
        .map_err(|error| {
            error!("Failed to initialize WSGI application: {error}");
            VetisError::hook(error.to_string())
        })?;

        Ok(WsgiWorker { func: app.0, env: app.1 })
    }

    /// Run one request in this worker's Python interpreter context.
    fn handle(&self, request: WsgiRequest) -> VetisResult<Response> {
        let (status_sender, status_receiver) = mpsc::channel();
        let callback = StartResponse::new(Some(status_sender));
        let response_body = Python::attach(|py| -> PyResult<Vec<u8>> {
            let func = self.func.bind(py);
            let environ = self.env.bind(py);
            environ.set_item(intern!(py, "wsgi.url_scheme"), "https")?;
            environ.set_item(intern!(py, "wsgi.input"), "")?;
            environ.set_item(intern!(py, "wsgi.errors"), "")?;
            environ.set_item(intern!(py, "REQUEST_METHOD"), request.method)?;
            environ.set_item(intern!(py, "QUERY_STRING"), request.query_string)?;
            environ.set_item(intern!(py, "PATH_INFO"), request.path)?;
            environ.set_item(intern!(py, "CONTENT_TYPE"), request.content_type)?;
            environ.set_item(intern!(py, "CONTENT_LENGTH"), request.content_length)?;

            let response = func.call1((environ, callback))?;
            let iterator = response.cast::<PyIterator>()?;
            let mut body = Vec::new();
            for item in iterator.try_iter()? {
                body.extend(item?.extract::<Vec<u8>>()?);
            }
            Ok(body)
        })
        .map_err(|error| {
            error!("Failed to run WSGI application: {error}");
            VetisError::hook(error.to_string())
        })?;

        let (status, response_headers) = status_receiver
            .try_recv()
            .map_err(|error| VetisError::hook(format!("WSGI app did not call start_response: {error}")))?;
        let status_code = status
            .split_whitespace()
            .next()
            .ok_or_else(|| VetisError::hook("Invalid WSGI status message"))?
            .parse::<StatusCode>()
            .map_err(|error| VetisError::hook(format!("Invalid WSGI status code: {error}")))?;

        let mut headers = HeaderMap::new();
        for (key, value) in response_headers {
            let name = HeaderName::from_bytes(key.as_bytes())
                .map_err(|error| VetisError::hook(format!("Invalid WSGI header name: {error}")))?;
            let value = HeaderValue::from_bytes(value.as_bytes())
                .map_err(|error| VetisError::hook(format!("Invalid WSGI header value: {error}")))?;
            headers.append(name, value);
        }

        Ok(Response::builder()
            .status(status_code)
            .headers(headers)
            .bytes(&response_body))
    }
}
