use super::*;
use crate::{
    backends::BackendManager, config::HostPaths, db::Database, pairing::PairingManager,
    secrets::SecretStore,
};
use axum::{
    routing::{get, post, put},
    Json, Router,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex as StdMutex,
};

fn offer(id: u64, price: f64, speed: f64) -> Value {
    json!({"id":id,"gpu_name":"test gpu","gpu_ram":24000,"num_gpus":1,"dlperf":speed,"reliability":0.99,
        "duration":86400,"dph_total":price,"inet_down_cost":0.01,"inet_up_cost":0.02})
}
#[test]
fn only_live_compatible_offers_and_unchanged_prices() {
    let data =
        json!({"offers":[offer(1,0.4,20.),offer(2,0.2,4.),offer(3,0.9,30.),offer(2,0.2,4.)]});
    let ranked = metrics::rank(
        &Database::in_memory().unwrap(),
        compatible(&data, 20000, 60).unwrap(),
        VAST,
        "abc",
        1000,
        21,
        60,
    )
    .unwrap();
    assert_eq!(
        ranked.iter().map(|o| o.offer.id).collect::<Vec<_>>(),
        vec![2, 1, 3]
    );
    let mut changed = ranked[0].offer.clone();
    changed.inet_up_cost += 0.001;
    assert!(!same_price(&ranked[0].offer, &changed));
    assert!(compatible(&data, 30000, 60).is_err());
    assert!(compatible(&json!({"offers":[]}), 1000, 60).is_err());
    assert!(!valid_path("owner/../secret"));
    assert!(!valid_path("file.gguf -e OTHER=x"));
}

#[test]
fn reads_public_mapped_port_only() {
    let mut info = json!({"public_ipaddr":"127.0.0.1","ports":{"8443/tcp":[{"HostPort":"30911"}]}});
    assert!(address(&info).is_none());
    info["public_ipaddr"] = json!("63.135.50.11");
    assert_eq!(address(&info).unwrap().port(), 30911);
}

#[tokio::test]
async fn paid_flow_requires_fresh_quote_and_verifies_deletion() {
    let created = Arc::new(AtomicUsize::new(0));
    let deleted = Arc::new(AtomicUsize::new(0));
    let observed = Arc::new(StdMutex::new(Value::Null));
    let server=Router::new()
        .route("/instances/",get(||async{Json(json!({"instances":[]}))}))
        .route("/users/current/",get(||async{Json(json!({"balance":4.25}))}))
        .route("/bundles/",post(||async{Json(json!({"offers":[offer(5,0.4,11.)]}))}))
        .route("/asks/5/",put({
            let count=created.clone();
            let saved=observed.clone();
            move |Json(body):Json<Value>|async move {
                count.fetch_add(1,Ordering::SeqCst);
                *saved.lock().unwrap()=body;
                Json(json!({"success":true,"new_contract":99}))
            }
        }))
        .route("/instances/99/",get({
            let saved=observed.clone();
            let count=deleted.clone();
            move ||async move {
                if count.load(Ordering::SeqCst)>=2 {return (StatusCode::NOT_FOUND,Json(Value::Null))}
                (StatusCode::OK,Json(json!({"instances":{"id":99,"label":saved.lock().unwrap()["label"],"actual_status":"loading"}})))
            }
        }).delete({
            let count=deleted.clone();
            move ||async move {count.fetch_add(1,Ordering::SeqCst);Json(json!({"success":true}))}
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut cloud = Cloud::new(true).unwrap();
    cloud.provider.base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    assert_eq!(cloud.provider.balance("fixture").await, Some(4.25));
    let (_dir, st) = state(cloud);
    st.secrets
        .set("vast_api_key", "fixture-super-secret")
        .unwrap();
    let q = Quote {
        provider: VAST.into(),
        offer: serde_json::from_value(offer(5, 0.4, 11.)).unwrap(),
        expires: now() + MIN,
        minutes: 60,
        vram: 16000,
        disk: 24,
        bytes: 4_000_000_000,
        file: "test/model/demo.gguf".into(),
        url: "https://huggingface.co/test/model/resolve/main/demo.gguf".into(),
        sha: "a".repeat(64),
    };
    let confirm = |yes| Confirm {
        quote_id: "q".into(),
        confirmed_by_user: yes,
    };
    assert!(st.cloud.start(&st, confirm(true)).await.is_err());
    st.cloud.quotes.lock().await.insert("q".into(), q.clone());
    assert!(st.cloud.start(&st, confirm(false)).await.is_err());
    let mut changed = q.clone();
    changed.offer.dph_total = 0.1;
    st.cloud.quotes.lock().await.insert("q".into(), changed);
    assert!(st.cloud.start(&st, confirm(true)).await.is_err());
    assert_eq!(created.load(Ordering::SeqCst), 0);
    st.cloud.quotes.lock().await.insert("q".into(), q);
    let s = st.cloud.start(&st, confirm(true)).await.unwrap();
    assert_eq!(s.external_instance_id.as_deref(), Some("99"));
    assert!(st.cloud.start(&st, confirm(true)).await.is_err());
    assert_eq!(created.load(Ordering::SeqCst), 1);
    let payload = observed.lock().unwrap().clone();
    assert!(!payload.to_string().contains("fixture-super-secret"));
    assert!(payload["onstart"].as_str().unwrap().len() <= 4048);
    assert!(st
        .cloud
        .provider
        .destroy("fixture", 99, "other")
        .await
        .is_err());
    assert_eq!(deleted.load(Ordering::SeqCst), 0);
    st.cloud.workers.lock().await.clear(); // simulated host restart
    st.cloud.tick(&st, false).await.unwrap();
    assert_eq!(lookup(&st, &s.id).unwrap().status, "stopping");
    st.cloud.tick(&st, false).await.unwrap();
    assert_eq!(lookup(&st, &s.id).unwrap().status, "terminated");
    assert!(!occupied(&st).unwrap());
    task.abort();
}

#[tokio::test]
#[ignore = "Uses local Python 3 for a loopback TLS worker, no provider requests"]
async fn local_tls_gateway_checks_token_deadlines_and_extension() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let identity = rcgen::generate_simple_self_signed(vec!["vetro.internal".into()]).unwrap();
    let pem = STANDARD.encode(identity.cert.pem() + &identity.key_pair.serialize_pem());
    let mut worker = Worker {
        bench: String::new(),
        disk_hour: 0.,
        initial_download: 0.,
        cert: reqwest::Certificate::from_der(identity.cert.der()).unwrap(),
        token: "test-only".into(),
        endpoint: None,
    };
    let deadline = now() / 1000 + 3600;
    // Import definitions without executing the external deployment entry point.
    let test = r#"
import sys
sys.path.insert(0,'src/cloud')
import worker as w
import io
class LocalModel(io.BytesIO):
    status = 200
    def __init__(self, host, port, timeout):
        assert (host,port) == ('127.0.0.1',8181)
        super().__init__(b'data: first\n\ndata: [DONE]\n\n')
    def request(self,method,path,data,headers):
        assert method=='POST' and path=='/v1/chat/completions'
        assert w.json.loads(data)['stream'] and 'Authorization' not in headers
        assert w.active==1
    def getresponse(self):
        return self
    def getheader(self,k,d):
        return 'text/event-stream'
w.http.client.HTTPConnection=LocalModel
import http.server,ssl,tempfile,base64,os,time
t=time.time()
w.idle=t-180
assert w.expired(t)
w.active=1
assert not w.expired(t)
assert w.expired(w.deadline)
w.idle=0
w.started=t-900
assert w.expired(t)
w.idle=t
w.active=0
w.started=t
with tempfile.TemporaryDirectory() as folder:
    pem=os.path.join(folder,'cert.pem')
    with open(pem,'wb') as f:
        f.write(base64.b64decode(os.environ['PEM']))
    ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(pem)
server=http.server.ThreadingHTTPServer(('127.0.0.1',0),w.Gateway)
server.context=ctx
print(server.server_port,flush=True)
server.serve_forever()
"#;
    let mut child = tokio::process::Command::new("python")
        .args(["-B", "-c", test])
        .env("PEM", pem)
        .env("VETRO_TOKEN", "test-only")
        .env("VETRO_END", deadline.to_string())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let port = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .next_line()
        .await
        .unwrap()
        .unwrap();
    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    worker.token = "bad".into();
    assert!(!worker.connect(addr).await.unwrap());
    worker.token = "test-only".into();
    assert!(worker.connect(addr).await.unwrap());
    let (client, url) = worker.endpoint.unwrap();
    let stream = client
        .post(format!("{url}/v1/chat/completions"))
        .json(&json!({"stream":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(stream.headers()["content-type"], "text/event-stream");
    assert_eq!(
        stream.text().await.unwrap(),
        "data: first\n\ndata: [DONE]\n\n"
    );
    for expected in [200, 409] {
        let response = client
            .post(format!("{url}/extend"))
            .json(&json!({"end":deadline+3600}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), expected);
    }
    child.kill().await.unwrap();
}

pub(super) fn state(cloud: Cloud) -> (tempfile::TempDir, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let paths = HostPaths::from_data_dir(dir.path().into()).unwrap();
    let hw=serde_json::from_value(json!({"os":"test","arch":"x","cpu":{"brand":"","physical_cores":1,
        "logical_cores":1,"usage_percent":0.0},"ram_total_mb":1,"ram_used_mb":0,"ram_available_mb":1,
        "gpus":[],"storage":{"mount_point":"","total_bytes":0,"available_bytes":0},
        "available_accelerators":[],"sampled_at_ms":0})).unwrap();
    let st = AppState {
        cloud,
        db: Database::in_memory().unwrap(),
        bind_port: 0,
        primary_is_wildcard: false,
        http: Client::new(),
        secrets: SecretStore::in_memory(),
        backends: BackendManager::new(Client::new(), paths.engines_dir.clone()),
        paths,
        pairing: PairingManager::new("test".into()),
        hardware: std::sync::RwLock::new(hw),
        download_cancels: Default::default(),
        events_tx: tokio::sync::broadcast::channel(1).0,
        lan_listener: tokio::sync::Mutex::new(None),
        remote: Default::default(),
        agent: Default::default(),
        mcp: Default::default(),
        sites: Default::default(),
        gateway: Default::default(),
        voice: Default::default(),
        engine_install: Default::default(),
        inference: Default::default(),
    };
    (dir, st)
}

#[tokio::test]
async fn runpod_catalog_create_recovery_stop_and_benchmarks() {
    use axum::{extract::Query, http::HeaderMap};
    let current = Arc::new(StdMutex::new(Value::Null));
    let saved = current.clone();
    let listed = current.clone();
    let detail = current.clone();
    let patch = current.clone();
    let delete = current.clone();
    let server=Router::new()
        .route("/billing/balance",get(||async{Json(json!({"balanceAmount":0.92}))}))
        .route("/catalog/gpus",get(|Query(query):Query<HashMap<String,String>>|async move{
            assert_eq!(query["include"],"AVAILABILITY");
            assert_eq!(query["product"],"POD");
            assert_eq!(query["cloud"],"SECURE");
            assert_eq!(query["minCudaVersion"],"12.8");
            let gpu=|gb:u32,stock:&str|json!({"id":"Test GPU","manufacturer":"NVIDIA","memory":gb,"secure":true,"price":{"secure":0.5},"availability":stock});
            Json(json!({"gpus":[gpu(8,"HIGH"),gpu(24,"LOW"),gpu(80,"NONE")]}))
        }))
        .route("/pods",post(move|headers:HeaderMap,Json(mut v):Json<Value>|async move{
            assert_eq!(headers["authorization"],"Bearer fixture-secret");
            assert_eq!(v["name"],label(headers["idempotency-key"].to_str().unwrap()));
            assert_eq!(v["gpu"]["count"],1);
            assert_eq!(v["gpu"]["id"],"Test GPU");
            assert_eq!(v["ports"][0],"8443/tcp");
            assert_eq!(v["env"]["VETRO_PROVIDER"],"runpod");
            assert_eq!(v["restarts"]["terminateOnExit"],true);
            assert!(!v.to_string().contains("fixture-secret"));
            v["id"]=json!("pod_1");
            v["cost"]=json!(0.5);
            v["status"]=json!("RUNNING");
            v["runtime"]=json!({"ports":[{"private":8443,"public":43210,"ip":"63.135.50.11","type":"tcp"}]});
            *saved.lock().unwrap()=v.clone();
            (StatusCode::CREATED,Json(v))
        }).get(move|Query(q):Query<HashMap<String,String>>|async move{
            if q.get("cursor").is_none() {
                return Json(json!({"pods":[],"pagination":{"hasNextPage":true,"nextCursor":"second"}}))
            }
            let v=listed.lock().unwrap();
            let pods=if v.is_null(){vec![]}else{vec![v.clone()]};
            Json(json!({"pods":pods,"pagination":{"hasNextPage":false}}))
        }))
        .route("/pods/pod_1",get(move||async move{
            let v=detail.lock().unwrap().clone();
            (if v.is_null(){StatusCode::NOT_FOUND}else{StatusCode::OK},Json(v))
        }).patch(move|Json(body):Json<Value>|async move{
            let mut pod=patch.lock().unwrap();
            pod["stopAt"]=body["stopAt"].clone();
            Json(pod.clone())
        }).delete(move||async move {
            *delete.lock().unwrap()=Value::Null;
            StatusCode::NO_CONTENT
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut cloud = Cloud::new(true).unwrap();
    cloud.runpod.base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let (_dir, st) = state(cloud);
    let st = Arc::new(st);
    let key = "fixture-secret";
    st.secrets.set("runpod_api_key", key).unwrap();
    let rp = &st.cloud.runpod;
    assert_eq!(rp.balance(key).await, Some(0.92));
    let gpu = rp.offers(key, 16000).await.unwrap();
    assert_eq!(gpu.len(), 1);
    let q = Quote {
        provider: RP.into(),
        offer: gpu[0].clone(),
        expires: now() + MIN,
        minutes: 60,
        vram: 16000,
        disk: 24,
        bytes: 4_000_000_000,
        file: "test/model/m.gguf".into(),
        url: "https://huggingface.co/test/model/resolve/main/m.gguf".into(),
        sha: "a".repeat(64),
    };
    let confirm = || Confirm {
        quote_id: "q".into(),
        confirmed_by_user: true,
    };
    let mut changed = q.clone();
    changed.offer.dph_total = 0.4;
    st.cloud.quotes.lock().await.insert("q".into(), changed);
    assert!(st.cloud.start(&st, confirm()).await.is_err());
    assert!(current.lock().unwrap().is_null());
    st.cloud.quotes.lock().await.insert("q".into(), q.clone());
    let mut s = st.cloud.start(&st, confirm()).await.unwrap();
    assert_eq!(model(&s), format!("runpod:{}", s.id));
    let pod = rp.provision(key, &s).await.unwrap().unwrap();
    assert_eq!(runpod::address(&pod).unwrap().port(), 43210);
    let mut other = s.clone();
    other.id = "other".into();
    assert!(rp.destroy(key, &other).await.is_err());
    assert!(!current.lock().unwrap().is_null());
    let rank = || {
        metrics::rank(&st.db, gpu.clone(), RP, &q.sha, 1_000_000_000, 24, 60)
            .unwrap()
            .remove(0)
    };
    let input=b"data: {\"timings\":{\"predicted_n\":100,\"predicted_ms\":2000}}\r\n\r\ndata: [DONE]\r\n\r\n";
    let mut incomplete = metrics::Meter::new(st.clone(), &model(&s)).await.unwrap();
    incomplete.push(&input[..input.len() - 10], true);
    drop(incomplete);
    assert!(rank().per_million(60).is_none());
    let mut meter = metrics::Meter::new(st.clone(), &model(&s)).await.unwrap();
    for part in input.chunks(3) {
        meter.push(part, true)
    }
    assert_eq!(rank().samples, 1);
    let mut plain = metrics::Meter::new(st.clone(), &model(&s)).await.unwrap();
    plain.push(
        br#"{"timings":{"predicted_n":60,"predicted_ms":1000}}"#,
        false,
    );
    plain.finish();
    let e = rank();
    assert_eq!(e.samples, 2);
    assert_eq!(e.tps, Some(55.));
    let mut ready = s.clone();
    ready.status = "running".into();
    ready.started_at_ms = now() - 60 * MIN;
    let stats = st.cloud.current_stats(&st, &[ready]);
    assert_eq!(stats[&s.id]["median_tps"], 55.);
    assert!((stats[&s.id]["estimated_spend_usd"].as_f64().unwrap() - 0.50329).abs() < 0.001);
    assert!((e.per_million(60).unwrap() - (0.5 + 2.4 / 730.) * 1e6 / (3600. * 55.)).abs() < 1e-8);
    assert!(st
        .db
        .speeds(&metrics::key(RP, "Test GPU", "different"))
        .unwrap()
        .is_empty());
    assert!(st
        .db
        .speeds(&metrics::key(VAST, "Test GPU", &q.sha))
        .unwrap()
        .is_empty());
    let end = s.expires_at_ms + 60 * MIN;
    rp.extend(key, &s, end).await.unwrap();
    s.expires_at_ms = end;
    assert!(rp.provision(key, &s).await.unwrap().is_some());
    current.lock().unwrap()["cost"] = json!(1.0);
    assert!(rp.provision(key, &s).await.is_err());
    s.external_instance_id = None;
    s.status = "unconfirmed".into();
    st.db.upsert_cloud_session(&s).unwrap();
    st.cloud.tick(&st, false).await.unwrap();
    assert_eq!(lookup(&st, &s.id).unwrap().status, "stopping");
    st.cloud.tick(&st, false).await.unwrap();
    assert_eq!(lookup(&st, &s.id).unwrap().status, "terminated");
    assert!(current.lock().unwrap().is_null());
    task.abort()
}

#[test]
fn rank_by_session_cost_and_reliable_history() {
    let db = Database::in_memory().unwrap();
    let offers: Vec<Offer> = (1..=4)
        .map(|n| {
            let mut o: Offer = serde_json::from_value(offer(n, n as f64 * 0.1, 1.)).unwrap();
            o.gpu_name = n.to_string();
            if n == 1 {
                o.inet_down_cost = 0.3
            }
            o
        })
        .collect();
    for _ in 0..105 {
        for (name, n) in [("1", 20), ("3", 75), ("4", 80)] {
            db.record_benchmark(&metrics::key(VAST, name, "sha"), n, 1000.)
                .unwrap()
        }
    }
    let ranked = metrics::rank(&db, offers, VAST, "sha", 10_000_000_000, 30, 60).unwrap();
    assert_eq!(
        ranked.iter().map(|v| v.offer.id).collect::<Vec<_>>(),
        [2, 3, 4]
    );
    assert_eq!(ranked[0].confidence, "unknown");
    assert_eq!(ranked[1].confidence, "high");
    assert_eq!(ranked[1].samples, 100);
}
