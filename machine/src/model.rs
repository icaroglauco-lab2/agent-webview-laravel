use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Mutex,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

pub const ORIGIN: &str = "http://127.0.0.1:18081";
pub const MODEL_NAME: &str = "MiniCPM5-2B Q4_K_M";
const FILE: &str = "MiniCPM5-2B-Q4_K_M.gguf";
const SIZE: u64 = 1_561_318_368;
const SHA256: &str = "ec2d5801640099e97d8d7e8003ad4d81f336e757811f03a26173dddf386602fd";
const URL: &str = "https://huggingface.co/openbmb/MiniCPM5-2B-GGUF/resolve/2079a22f3beaa4e306449978533478fe0522f4b3/MiniCPM5-2B-Q4_K_M.gguf";

#[derive(Clone, serde::Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Status {
    Checking,
    Downloading { received: u64, total: u64 },
    Starting,
    Ready,
    Failed { message: String },
}

pub static STATUS: Mutex<Status> = Mutex::new(Status::Checking);

fn publish(status: Status) {
    *STATUS.lock().unwrap() = status;
}

pub struct ManagedModel {
    stop: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl ManagedModel {
    pub fn start() -> Self {
        let (stop, signal) = mpsc::channel();
        let worker = thread::spawn(move || match provision(&signal) {
            Ok(mut server) => {
                publish(Status::Ready);
                loop {
                    match signal.recv_timeout(Duration::from_millis(350)) {
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        _ => break,
                    }
                    if let Ok(Some(exit)) = server.0.try_wait() {
                        publish(Status::Failed {
                            message: format!(
                                "llama-server exited with {exit}. See .runtime/llama-server.log."
                            ),
                        });
                        break;
                    }
                }
            }
            Err(error) => publish(Status::Failed {
                message: error.to_string(),
            }),
        });
        Self {
            stop: Some(stop),
            worker: Some(worker),
        }
    }
}

impl Drop for ManagedModel {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn provision(signal: &Receiver<()>) -> Result<Server, Box<dyn std::error::Error>> {
    let cache = std::env::var_os("AGENT_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".runtime/models"));
    fs::create_dir_all(&cache)?;
    let model = cache.join(FILE);
    if !verified(&model, signal)? {
        download(&model, signal)?;
    }
    check_stop(signal)?;
    publish(Status::Starting);

    let path = std::env::var_os("LLAMA_SERVER_PATH")
        .map(PathBuf::from)
        .or_else(|| {
            let path = PathBuf::from(".runtime/bin/llama-server.exe");
            path.is_file().then_some(path)
        })
        .unwrap_or_else(|| PathBuf::from("llama-server.exe"));
    fs::create_dir_all(".runtime")?;
    let log = File::create(".runtime/llama-server.log")?;
    let mut server = Server(
        Command::new(path)
            .arg("-m")
            .arg(model.canonicalize()?)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "18081",
                "--alias",
                crate::agent::MODEL_ID,
                "--jinja",
                "-c",
                "2048",
            ])
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|error| {
                format!(
                    "Could not start llama-server. Set LLAMA_SERVER_PATH to its executable. {error}"
                )
            })?,
    );

    let client = Client::builder().timeout(Duration::from_secs(1)).build()?;
    let deadline = Instant::now() + Duration::from_secs(75);
    while Instant::now() < deadline {
        check_stop(signal)?;
        if let Some(exit) = server.0.try_wait()? {
            return Err(
                format!("llama-server exited with {exit}. See .runtime/llama-server.log.").into(),
            );
        }
        let healthy = client
            .get(format!("{ORIGIN}/health"))
            .send()
            .is_ok_and(|response| response.status().is_success());
        if healthy {
            if let Ok(response) = client
                .get(format!("{ORIGIN}/v1/models"))
                .send()
                .and_then(|r| r.error_for_status())
            {
                if let Ok(body) = response.json::<serde_json::Value>() {
                    if body["data"].as_array().is_some_and(|models| {
                        models
                            .iter()
                            .any(|model| model["id"] == crate::agent::MODEL_ID)
                    }) {
                        return Ok(server);
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
    Err("llama-server did not become ready. See .runtime/llama-server.log.".into())
}

fn verified(path: &Path, signal: &Receiver<()>) -> io::Result<bool> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if file.metadata()?.len() != SIZE {
        return Ok(false);
    }
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        check_stop(signal)?;
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()) == SHA256)
}

fn download(destination: &Path, signal: &Receiver<()>) -> Result<(), Box<dyn std::error::Error>> {
    publish(Status::Downloading {
        received: 0,
        total: SIZE,
    });
    let temporary = destination.with_extension("gguf.part");
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(25))
            .build()?;
        let mut response = client.get(URL).send()?.error_for_status()?;
        let mut file = File::create(&temporary)?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1024 * 1024];
        let mut received = 0;
        loop {
            check_stop(signal)?;
            let count = response.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            received += count as u64;
            if received > SIZE {
                return Err("Model download exceeded its expected size.".into());
            }
            file.write_all(&buffer[..count])?;
            hash.update(&buffer[..count]);
            publish(Status::Downloading {
                received,
                total: SIZE,
            });
        }
        if received != SIZE || format!("{:x}", hash.finalize()) != SHA256 {
            return Err("The downloaded model failed verification. Restart to retry.".into());
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, destination)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn check_stop(signal: &Receiver<()>) -> io::Result<()> {
    match signal.try_recv() {
        Err(TryRecvError::Empty) => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Model setup was canceled.",
        )),
    }
}
