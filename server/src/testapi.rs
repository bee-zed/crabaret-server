//! A server in a folder of its own, for tests of what apps are answered. Requests go straight to
//! the request handler, so no port is opened.
use crate::{config::Config, store::Store, util::random_hex, App};
use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc};

pub struct Server {
    pub app: Arc<App>,
    /// Where the files of the test lie, and the server's own data
    pub dir: PathBuf,
    token: String,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
/// What the program that runs the server is given
const CONTROL: &str = "test-token-0123456789";
/// What a sign-in says about the app
const APP: &str = r#"MediaBrowser Client="t", Device="t", DeviceId="t", Version="1""#;

impl Server {
    /// Makes `files`, each of one byte, and reads them as the `libraries`: name, kind and folder.
    /// The first user is an administrator and is signed in.
    pub async fn new(files: &[&str], libraries: &[(&str, &str, &str)]) -> Server {
        Server::started(files, libraries, Some(CONTROL)).await
    }
    /// The same, but run by no program: as on a computer, where no phone converts
    pub async fn alone(files: &[&str], libraries: &[(&str, &str, &str)]) -> Server {
        Server::started(files, libraries, None).await
    }
    async fn started(
        files: &[&str],
        libraries: &[(&str, &str, &str)],
        control: Option<&str>,
    ) -> Server {
        let dir = std::env::temp_dir().join(format!("api-{}", random_hex(8)));
        fs::create_dir_all(&dir).unwrap();
        let dir = crate::platform::plain(dir);
        for f in files {
            let p = dir.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap()
        }
        let libraries: Vec<_> = libraries
            .iter()
            .map(|(name, kind, folder)| {
                json!({ "name": name, "kind": kind, "paths": [dir.join(folder)] })
            })
            .collect();
        let conf_path = dir.join("data/config.json");
        let mut c: Config = serde_json::from_value(json!({ "libraries": libraries })).unwrap();
        crate::config::give_ids(&mut c.libraries);
        let store = Store::open(&dir.join("data")).unwrap();
        store.add_user("boss", "", "", "pw1234", true).unwrap();
        let mut app = App::new(store, dir.join("data"), c, conf_path);
        app.control = control.map(str::to_string);
        let app = Arc::new(app);
        let mut server = Server {
            app,
            dir,
            token: String::new(),
        };
        server.scan();
        let sign_in = json!({ "Username": "boss", "Pw": "pw1234" });
        let v = server.post("/Users/AuthenticateByName", sign_in).await;
        server.token = v.1["AccessToken"].as_str().unwrap().into();
        server
    }
    /// Signs in as an ordinary user, who is made for this
    pub async fn become_ordinary(&mut self) {
        self.app
            .store
            .add_user("kim", "", "", "pw1234", false)
            .unwrap();
        self.token.clear();
        let sign_in = json!({ "Username": "kim", "Pw": "pw1234" });
        let v = self.post("/Users/AuthenticateByName", sign_in).await;
        self.token = v.1["AccessToken"].as_str().unwrap().into();
    }
    pub fn sign_out(&mut self) {
        self.token.clear()
    }
    pub fn scan(&self) {
        self.app.read_once(true);
    }
    /// The status and the answer. `path` may have a query.
    pub async fn send(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let token = match self.token.as_str() {
            "" => String::new(),
            t => format!(r#", Token="{t}""#),
        };
        let body = match body {
            Value::Null => Body::empty(),
            v => Body::from(v.to_string()),
        };
        let auth = match path.starts_with("/_module/") {
            true => format!("Bearer {CONTROL}"),
            false => format!("{APP}{token}"),
        };
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("Authorization", auth)
            .header("Content-Type", "application/json")
            .body(body)
            .unwrap();
        let peer = ConnectInfo("127.0.0.1:50000".parse().unwrap());
        let r = crate::api::handle(State(self.app.clone()), peer, req).await;
        let status = r.status().as_u16();
        let bytes = axum::body::to_bytes(r.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
    /// Sends a body as it is, with this Authorization header: the status of the answer
    pub async fn send_raw(&self, path: &str, authorization: &str, body: Vec<u8>) -> u16 {
        let req = Request::builder()
            .method("POST")
            .uri(path)
            .header("Authorization", authorization)
            .header("Content-Type", "application/octet-stream")
            .body(Body::from(body))
            .unwrap();
        let peer = ConnectInfo("127.0.0.1:50000".parse().unwrap());
        let r = crate::api::handle(State(self.app.clone()), peer, req).await;
        r.status().as_u16()
    }
    /// What the program that runs the server signs its requests with
    pub fn control(&self) -> String {
        format!("Bearer {CONTROL}")
    }
    pub async fn get(&self, path: &str) -> Value {
        let (status, v) = self.send("GET", path, Value::Null).await;
        assert_eq!(status, 200, "{path}: {v}");
        v
    }
    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.send("POST", path, body).await
    }
}
