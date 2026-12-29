mod support;

use airoom_core::{
    bmad::{Action, Command, Flow, Spec, Status, Task},
    config::ConfigStore,
    models::RoomKind,
    plugins::workflow::Outcome,
    runtime::AppRuntime,
};
use serde_json::{json, Value};
use std::{
    fs,
    net::Ipv4Addr,
    path::Path,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    time::{sleep, timeout, Duration},
};

struct Trial {
    _temp: tempfile::TempDir,
    rt: AppRuntime,
    ws: String,
    room: String,
    members: Vec<String>,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl Trial {
    async fn setup() -> Self {
        Self::with_provider("openai", |_, _| {}).await
    }

    async fn with_provider(
        id: &str,
        setup: impl FnOnce(&Path, &mut airoom_core::models::ProviderConfig),
    ) -> Self {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let store = ConfigStore::with_global_dir(temp.path().join("config")).unwrap();
        let mut cfg = store.load_global_config().unwrap();
        let provider = cfg.providers.iter_mut().find(|p| p.id == id).unwrap();
        provider.base_url = format!("http://{}", listener.local_addr().unwrap());
        setup(temp.path(), provider);
        for member in &mut cfg.agent_templates {
            member.provider_id = provider.id.clone();
            member.can_use_fs = true;
            member.skill_ids.push("hardware-review".into());
        }
        store.save_global_config(&cfg).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mut reader = BufReader::new(stream);
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        len = value.trim().parse().unwrap();
                    }
                }
                let mut buf = vec![0; len];
                reader.read_exact(&mut buf).await.unwrap();
                let request: Value = serde_json::from_slice(&buf).unwrap();
                let action=request["tools"].as_array().and_then(|tools| tools.iter().find(|t|t["function"]["name"]=="hardware_query"))
                    .map(|tool| {
                        if tool["function"]["parameters"]["properties"]["action"]["enum"].as_array().unwrap().contains(&json!("native")){
                            json!({"action":"native","plan":{"schematic":[{"set":"R1","value":"470"}],"board":[{"import_netlist":{"match_mode":"uuid"}}]}})
                        } else {json!({"action":"inspect"})}
                    });
                let delta = match action {
                    Some(args) if request["messages"].as_array().unwrap().len() == 2 => {
                        json!({"tool_calls":[{"index":0,"id":"sample","type":"function","function":{"name":"hardware_query","arguments":args.to_string()}}]})
                    }
                    _ => json!({"content":"Stage report\n[BMAD_OK]"}),
                };
                seen.lock().unwrap().push(request);
                let data = json!({"choices":[{"delta":delta}]});
                let response=format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {data}\n\ndata: [DONE]\n\n");
                reader
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        let rt = AppRuntime::with_config_store(store).unwrap();
        let work = temp.path().join("work");
        fs::create_dir(&work).unwrap();
        let snap = rt.open_workspace(&work).unwrap();
        let room = snap
            .rooms
            .into_iter()
            .find(|r| r.kind == RoomKind::Group)
            .unwrap();
        Self {
            _temp: temp,
            rt,
            ws: snap.workspace.id,
            room: room.id,
            members: room.member_ids,
            requests,
        }
    }
    fn spec(&self, flow: Flow, extension: Value) -> Spec {
        let people = match flow {
            Flow::Feature => vec![0, 0, 1, 2, 3],
            Flow::Fix => vec![1, 2, 3],
            Flow::Review => vec![3],
        };
        let members = people
            .iter()
            .map(|&i| self.members[i].clone())
            .collect::<Vec<_>>();
        serde_json::from_value(json!({"flow":flow,"goal":"Inspect design","criteria":["Verifiable report"],"members":members,"extension":extension})).unwrap()
    }
    fn command(&self, t: Option<&Task>, action: Action) -> airoom_core::error::Result<()> {
        self.rt.bmad_command(
            &self.ws,
            &self.room,
            Command {
                id: t.map(|t| t.id.clone()).unwrap_or_default(),
                version: t.map_or(0, |t| t.version),
                action,
            },
        )
    }
    fn current(&self) -> Task {
        self.rt.bmad_tasks(&self.ws, &self.room).unwrap().remove(0)
    }
    async fn step(&self, action: Action, status: Status) -> Task {
        self.command(Some(&self.current()), action).unwrap();
        timeout(Duration::from_secs(120), async {
            loop {
                let task = self.current();
                if task.status != Status::Running {
                    assert_eq!(task.status, status, "{}", task.error);
                    return task;
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap()
    }
    async fn query(&self, req: Value) -> Value {
        self.rt
            .hardware_query(&self.ws, Some(&self.room), req)
            .await
            .unwrap()
    }
    fn create(&self, flow: Flow, link: Value) {
        self.command(
            None,
            Action::Create {
                spec: self.spec(flow, link),
            },
        )
        .unwrap()
    }
}

#[tokio::test]
#[ignore = "requires a signed hardware package in AIROOM_TEST_PLUGIN_DIR"]
async fn ordinary_requests_are_identical_across_install_states() {
    let t = Trial::setup().await;
    let mut baseline = None;
    for state in ["absent", "enabled", "disabled", "uninstalled"] {
        match state {
            "enabled" => support::install(&t.rt, "hardware"),
            "disabled" => {
                t.rt.plugins().manage("hardware", "disable").unwrap();
            }
            "uninstalled" => {
                t.rt.plugins().manage("hardware", "uninstall").unwrap();
            }
            _ => (),
        }
        for flow in [Flow::Feature, Flow::Fix, Flow::Review] {
            t.create(flow, Value::Null);
            if flow == Flow::Feature {
                t.step(Action::Start, Status::Confirm).await;
                t.step(Action::Confirm, Status::Acceptance).await;
            } else {
                t.step(Action::Start, Status::Acceptance).await;
            }
            t.step(
                Action::Save {
                    evidence: vec!["Review".into()],
                },
                Status::Acceptance,
            )
            .await;
            t.step(Action::Accept, Status::Done).await;
        }
        let requests = std::mem::take(&mut *t.requests.lock().unwrap());
        assert_eq!(requests.len(), 9);
        if let Some(previous) = &baseline {
            assert!(
                previous == &requests,
                "Ordinary prompts or tools changed in {state}"
            );
        } else {
            baseline = Some(requests)
        }
    }
}

#[tokio::test]
#[ignore = "requires a signed hardware package, KiCad runtime and AIROOM_BMAD_FIXTURE"]
async fn signed_review_is_version_bound_and_history_survives_uninstall() {
    let t = Trial::setup().await;
    let src = std::env::var_os("AIROOM_BMAD_FIXTURE").unwrap();
    let work = t._temp.path().join("work");
    for item in fs::read_dir(&src).unwrap().flatten() {
        if item.file_type().unwrap().is_file() {
            fs::copy(item.path(), work.join(item.file_name())).unwrap();
        }
    }
    support::install(&t.rt, "hardware");
    let path = "G431Control.kicad_pro";
    let revision = t.query(json!({"action":"inspect","path":path})).await["revision"].clone();
    let mut link = json!({"plugin":"hardware","path":path,"revision":revision,"checks":["ERC","DRC","CubeMX"],
        "inputs":json!({"firmware":{"ref":"U1","expected":{"TX485":"USART2_TX"},"ioc":"Mcu.CPN=STM32G431RBT6\nMcu.Package=LQFP64\nPA2.Signal=GPIO_Input\nPA13.Signal=GPIO_Output\n"}}).to_string()});
    let listing = t.rt.plugins().list();
    let profile = &listing
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "hardware")
        .unwrap()["bmad"];
    let modern = profile["checks"]
        .as_array()
        .unwrap()
        .contains(&json!("CubeMX"));
    if modern {
        fs::create_dir(work.join("fab")).unwrap();
        for file in fs::read_dir(Path::new(&src).join("fab")).unwrap().flatten() {
            if file.file_type().unwrap().is_file() {
                fs::copy(file.path(), work.join("fab").join(file.file_name())).unwrap();
            }
        }
        link["checks"] = json!(["ERC", "DRC", "CubeMX", "Batch"]);
    } else {
        assert!(t
            .command(
                None,
                Action::Create {
                    spec: t.spec(Flow::Review, link.clone())
                }
            )
            .is_err());
        link["checks"] = json!(["ERC", "DRC"]);
        link["inputs"] = json!("");
    }
    t.create(Flow::Review, link);
    t.rt.plugins().manage("hardware", "disable").unwrap();
    assert!(t.command(Some(&t.current()), Action::Start).is_err());
    t.rt.plugins().manage("hardware", "enable").unwrap();
    let report = t.step(Action::Start, Status::Acceptance).await;
    let record = &report.extension_records[0];
    assert_eq!(
        record.outcome,
        if modern {
            Outcome::Findings
        } else {
            Outcome::Clear
        }
    );
    if modern {
        assert!(record.result["batchRevision"].is_string());
        assert!(record.result["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r[0] == "CubeMX" && r[1] == "error" && r.to_string().contains("PA2")));
    }
    {
        let requests = t.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0]["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("hardware:design-audit"),
            modern
        );
        assert!(!requests[0]["tools"].to_string().contains("write_file"));
        assert!(!requests[0]["tools"].to_string().contains("read_file"));
        assert_eq!(
            requests[0]["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("hardware:firmware-check"),
            modern
        );
        assert!(
            requests[1]["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_str()
                .unwrap()
                .contains(revision.as_str().unwrap())
        );
    }
    let saved = t
        .step(
            Action::Save {
                evidence: vec!["Report received".into()],
            },
            Status::Acceptance,
        )
        .await;
    let original = fs::read(work.join(path)).unwrap();
    fs::write(work.join(path), b"{}").unwrap();
    assert!(t.command(Some(&saved), Action::Accept).is_err());
    fs::write(work.join(path), original).unwrap();
    if modern {
        let drill = fs::read_dir(work.join("fab"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|p| p.extension().is_some_and(|ext| ext == "drl"))
            .unwrap();
        let data = fs::read(&drill).unwrap();
        fs::write(&drill, [data.as_slice(), b"\n"].concat()).unwrap();
        assert!(t.command(Some(&saved), Action::Accept).is_err());
        fs::write(&drill, data).unwrap();
    }
    t.step(Action::Accept, Status::Done).await;
    t.rt.plugins().manage("hardware", "uninstall").unwrap();
    assert_eq!(t.current().extension_records.len(), 1);
}

#[tokio::test]
#[ignore = "requires signed hardware and Backplane with native example 7"]
async fn preview_requires_a_real_approval_and_two_new_checks() {
    let t = Trial::setup().await;
    support::install(&t.rt, "hardware");
    let plan = t.query(json!({"action":"native_example","index":7})).await;
    let seed = t.query(json!({"action":"native","plan":plan})).await;
    t.query(json!({"action":"publish","proposal":seed["proposal"]}))
        .await;
    let path = &seed["project"];
    let work = t._temp.path().join("work");
    let original_csv = work
        .join(path.as_str().unwrap())
        .with_file_name("placement.csv");
    fs::write(&original_csv, "Stale placement").unwrap();
    let before = t.query(json!({"action":"inspect","path":path})).await;
    let assembly = json!({"assembly":{"clearance":0.5,"parts":[{"name":"Foot","at":[3,-8,-4],"features":[
        {"op":"new","kind":"box","at":[0,0,0],"size":[4,4,3]}]}]}});
    t.create(Flow::Feature,json!({"plugin":"hardware","path":path,"revision":before["revision"],"checks":["ERC","DRC","Assembly","Placement"],"inputs":assembly.to_string(),"propose":true}));
    t.step(Action::Start, Status::Confirm).await;
    {
        let requests = t.requests.lock().unwrap();
        let profile = t.rt.plugins().list();
        if profile.as_array().unwrap().iter().any(|p| {
            p["bmad"]["skills"]
                .to_string()
                .contains("hardware:workflow-planning")
        }) {
            assert!(requests[1]["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("hardware:workflow-planning"));
        }
        assert!(!requests[1]["tools"].to_string().contains("hardware_query"));
    }
    let task = t.step(Action::Confirm, Status::AwaitingUser).await;
    assert!(t
        .command(
            Some(&task),
            Action::Respond {
                approved: true,
                note: String::new()
            }
        )
        .is_err());
    let req = json!({"action":"bmad_preview","task":task.id,"version":task.version});
    let preview = t.query(req).await;
    let mut save = json!({"action":"bmad_publish","version":preview["version"],"task":task.id,"proposal":"stale"});
    assert!(t
        .rt
        .hardware_query(&t.ws, Some(&t.room), save.clone())
        .await
        .is_err());
    save["proposal"] = preview["result"]["proposal"].clone();
    t.rt.plugins().manage("hardware", "disable").unwrap();
    t.rt.plugins().manage("hardware", "enable").unwrap();
    assert!(t
        .rt
        .hardware_query(&t.ws, Some(&t.room), save.clone())
        .await
        .is_err());
    let next = t
        .query(json!({"action":"bmad_preview","task":task.id,"version":preview["version"]}))
        .await;
    save["version"] = next["version"].clone();
    save["proposal"] = next["result"]["proposal"].clone();
    let receipt = t.query(save.clone()).await;
    assert!(t
        .rt
        .hardware_query(&t.ws, Some(&t.room), save)
        .await
        .is_err());
    let project = &receipt["result"]["project"];
    assert_ne!(project, path);
    use sha2::{Digest, Sha256};
    let csv = fs::read_to_string(
        work.join(project.as_str().unwrap())
            .with_file_name("placement.csv"),
    )
    .unwrap();
    assert!(csv
        .lines()
        .any(|line| line.contains("R1") && line.contains("470")));
    assert_eq!(fs::read_to_string(original_csv).unwrap(), "Stale placement");
    let hash = format!("{:x}", Sha256::digest(csv.as_bytes()));
    assert_eq!(next["result"]["placement"]["sha256"], hash);
    assert_eq!(receipt["result"]["placementSha256"], hash);
    assert_eq!(
        receipt["result"]["revision"],
        next["result"]["copyRevision"]
    );
    assert!(Path::new(project.as_str().unwrap()).is_relative());
    assert_eq!(
        before,
        t.query(json!({"action":"inspect","path":path})).await
    );
    let completed = t.step(Action::Start, Status::Acceptance).await;
    assert_eq!(completed.extension_records.len(), 3);
    assert!(t
        .requests
        .lock()
        .unwrap()
        .iter()
        .all(|r| !r["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("hardware:firmware-check")));
    for record in &completed.extension_records[1..] {
        assert_eq!(&record.path, project);
        assert_eq!(record.result["assembly"]["status"], "clear");
        assert_eq!(record.revision, receipt["result"]["revision"]);
        assert!(record.result["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c[0] == "Placement" && c[1] == "clear"));
        assert_eq!(record.outcome, Outcome::Clear);
    }
    t.step(
        Action::Save {
            evidence: vec!["Reviewed".into()],
        },
        Status::Acceptance,
    )
    .await;
    t.step(Action::Accept, Status::Done).await;
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn cli_trial(name: &str, code: &str) -> Trial {
    use std::os::unix::fs::PermissionsExt;
    Trial::with_provider(name, |dir, provider| {
        let python = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|p| p.join("python3"))
            .find(|p| p.is_file())
            .unwrap();
        let stub = dir.join("provider");
        fs::write(&stub, format!("#!{}\n{code}", python.display())).unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
        provider.base_url = stub.to_string_lossy().into();
    })
    .await
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
#[ignore = "requires signed hardware and Backplane with native example 7"]
async fn codex_scoped_review_rejects_other_projects_and_unscoped_operations() {
    let code = r#"
import json,sys
def send(**values):
    print(json.dumps(values),flush=True)
for line in sys.stdin:
    msg=json.loads(line)
    if msg.get('method')=='initialize':
        send(id=msg['id'],result={})
    if msg.get('method')=='thread/start':
        opts=msg['params']
        assert opts['sandbox']=='read-only' and opts['approvalPolicy']=='never'
        assert [t['name'] for t in opts['dynamicTools']]==['hardware_query']
        assert 'native' not in opts['dynamicTools'][0]['inputSchema']['properties']['action']['enum']
        send(id=msg['id'],result={'thread':{'id':'chat'}})
    if msg.get('method')=='turn/start':
        send(id=msg['id'],result={'turn':{'id':'work'}})
        for i,req in enumerate([{'action':'inspect','path':'wrong.kicad_pro'}, {'action':'publish'},
                                {'action':'route','plan':{}},{'action':'review'}]):
            send(id=i+5,method='item/tool/call',params={'threadId':'chat','turnId':'work',
                'tool':'hardware_query','arguments':req})
            reply=json.loads(next(sys.stdin))['result']
            assert reply['success']==(i==3)
        assert json.loads(reply['contentItems'][0]['text'])['revision']
        send(method='item/agentMessage/delta',params={'delta':'Checked\n[BMAD_OK]'})
        send(method='turn/completed',params={'turn':{'status':'completed'}})
        break
"#;
    let t = cli_trial("codex-cli", code).await;
    support::install(&t.rt, "hardware");
    let plan = t.query(json!({"action":"native_example","index":7})).await;
    let seed = t.query(json!({"action":"native","plan":plan})).await;
    t.query(json!({"action":"publish","proposal":seed["proposal"]}))
        .await;
    let path = &seed["project"];
    let before = t.query(json!({"action":"inspect","path":path})).await;
    t.create(Flow::Review,json!({"plugin":"hardware","path":path,"revision":before["revision"],"checks":["ERC","DRC"]}));
    let completed = t.step(Action::Start, Status::Acceptance).await;
    assert_eq!(completed.extension_records[0].outcome, Outcome::Clear);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
#[ignore = "requires a signed scoped MCP helper and Backplane with native example 7"]
async fn claude_scoped_mcp_forwards_only_real_previews_for_approval() {
    let code = r#"
import json,sys,subprocess
args=sys.argv
assert '--dangerously-skip-permissions' not in args and '--strict-mcp-config' in args
assert args[args.index('--tools')+1]==''
config=json.loads(args[args.index('--mcp-config')+1])['mcpServers']
assert list(config)==['airoom']
m=config['airoom']
assert m['args'][0]=='--bmad'
assert json.loads(next(sys.stdin))['type']=='user'
with subprocess.Popen([m['command'],*m['args']],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True) as p:
    def rpc(i,method,params):
        print(json.dumps(dict(jsonrpc='2.0',id=i,method=method,params=params)),file=p.stdin,flush=True)
        reply=json.loads(p.stdout.readline())
        assert reply['id']==i
        return reply['result']
    assert 'tools' in rpc(1,'initialize',{})['capabilities']
    print(json.dumps(dict(jsonrpc='2.0',method='notifications/initialized')),file=p.stdin,flush=True)
    tools=rpc(2,'tools/list',{})['tools']
    assert len(tools)==1 and tools[0]['name']=='hardware_query'
    assert 'native' in tools[0]['inputSchema']['properties']['action']['enum']
    def call(i,**arguments):
        return rpc(i,'tools/call',{'name':'hardware_query','arguments':arguments})
    assert call(3,action='publish')['isError']
    assert call(4,action='inspect',path='wrong.kicad_pro')['isError']
    reply=call(5,action='native',plan={'schematic':[{'set':'R1','value':'470'}],
                                     'board':[{'import_netlist':{'match_mode':'uuid'}}]})
    assert not reply['isError'] and json.loads(reply['content'][0]['text'])['status']=='preview'
    p.stdin.close()
    assert p.wait(timeout=5)==0
print(json.dumps({'type':'result','result':'Verified proposal\n[BMAD_OK]'}),flush=True)
"#;
    let t = cli_trial("claude-cli", code).await;
    support::install(&t.rt, "hardware");
    let plan = t.query(json!({"action":"native_example","index":7})).await;
    let seed = t.query(json!({"action":"native","plan":plan})).await;
    t.query(json!({"action":"publish","proposal":seed["proposal"]}))
        .await;
    let path = &seed["project"];
    let before = t.query(json!({"action":"inspect","path":path})).await;
    t.create(Flow::Fix,json!({"plugin":"hardware","path":path,"revision":before["revision"],"checks":["ERC","DRC"],"propose":true}));
    let task = t.step(Action::Start, Status::AwaitingUser).await;
    assert_eq!(
        task.extension_state.unwrap().pending.unwrap().plan["schematic"][0]["value"],
        "470"
    );
    assert_eq!(
        before,
        t.query(json!({"action":"inspect","path":path})).await
    );
}

#[tokio::test]
#[ignore = "requires a signed review extension, KiCad, Backplane and ngspice"]
async fn dc_rework_uses_measured_results_even_if_the_model_says_ok() {
    let t = Trial::setup().await;
    support::install(&t.rt, "hardware");
    let mut plan = t.query(json!({"action":"native_example","index":0})).await;
    let mut op = plan["schematic"][1].clone();
    op.as_object_mut().unwrap().remove("sheet");
    op["add"][0]["symbol"]["pins"] = json!({"1":"VIN","2":"LED_A"});
    op["add"][1]["symbol"]["pins"] = json!({"1":"LED_A","2":"GND"});
    plan["schematic"] = json!([op]);
    plan["board"].as_array_mut().unwrap().pop();
    let seed = t.query(json!({"action":"native","plan":plan})).await;
    t.query(json!({"action":"publish","proposal":seed["proposal"]}))
        .await;
    let path = &seed["project"];
    let before = t.query(json!({"action":"inspect","path":path})).await;
    let mut inputs = json!({"simulation":{"net":"/LED_A","minV":2.4,"maxV":2.6,"plan":{
        "models":{"R1":["R",["1","2"],1000],"R2":["R",["1","2"],1000]},
        "ground":"GND","sources":[["V","/VIN","GND",5]],"vary":1,"sweep":[0.5,1,2]
    }}});
    let mut spec = t.spec(
        Flow::Fix,
        json!({"plugin":"hardware","path":path,"revision":before["revision"],
        "checks":["Simulation"],"inputs":inputs.to_string()}),
    );
    spec.auto_fix_limit = 1;
    t.command(None, Action::Create { spec: spec.clone() })
        .unwrap();
    let failed = t.step(Action::Start, Status::Changes).await;
    assert_eq!(failed.extension_state.as_ref().unwrap().round, 1);
    assert_eq!(failed.extension_records.len(), 2);
    for (i, record) in failed.extension_records.iter().enumerate() {
        assert_eq!(record.round, i);
        assert_eq!(record.outcome, Outcome::Findings);
        assert_eq!(
            record.result["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r[0] == "Simulation" && r[1] == "error")
                .count(),
            2
        );
    }
    assert!(t
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|r| r["messages"][1]["content"]
            .as_str()
            .is_some_and(|c| c.contains("dc range") && c.contains("\"historical\":true"))));
    assert!(t.command(Some(&failed), Action::Accept).is_err());
    inputs["simulation"]["plan"]["sweep"] = json!([1]);
    spec.extension.as_mut().unwrap().inputs = inputs.to_string();
    t.step(Action::Edit { spec }, Status::Ready).await;
    let complete = t.step(Action::Start, Status::Acceptance).await;
    assert_eq!(complete.extension_records.len(), 4);
    assert_eq!(complete.extension_records[3].outcome, Outcome::Clear);
    assert_ne!(
        complete.extension_records[3].inputs,
        complete.extension_records[0].inputs
    );
}

#[tokio::test]
async fn required_preview_survives_removal_and_needs_its_own_approval() {
    use airoom_core::bmad::Stage;
    let t = Trial::setup().await;
    let mut spec = t.spec(Flow::Feature, Value::Null);
    spec.preview_before_build = true;
    assert!(t
        .command(None, Action::Create { spec: spec.clone() })
        .is_err());
    spec.extras.push(Stage::UiDesign);
    spec.extra_positions.push(2);
    spec.members.insert(2, t.members[1].clone());
    t.command(None, Action::Create { spec: spec.clone() })
        .unwrap();
    for revision in 1..=2 {
        t.step(Action::Start, Status::Confirm).await;
        let preview = t.step(Action::Confirm, Status::AwaitingUser).await;
        assert_eq!(preview.revision, revision);
        assert_eq!(preview.stage(), Stage::UiDesign);
        let again = t
            .step(
                Action::Respond {
                    approved: false,
                    note: "Revise preview".into(),
                },
                Status::AwaitingUser,
            )
            .await;
        assert_eq!(again.stage(), Stage::UiDesign);
        t.step(
            Action::Respond {
                approved: true,
                note: String::new(),
            },
            Status::Acceptance,
        )
        .await;
        if revision == 1 {
            t.step(Action::Edit { spec: spec.clone() }, Status::Ready)
                .await;
        }
    }
    t.step(
        Action::Save {
            evidence: vec!["Checked".into()],
        },
        Status::Acceptance,
    )
    .await;
    t.step(Action::Accept, Status::Done).await;
}

#[tokio::test]
async fn history_pages_are_room_bound_and_exclude_active_tasks() {
    let t = Trial::setup().await;
    let mut ids = Vec::new();
    for i in 0..32 {
        let mut spec = t.spec(Flow::Review, Value::Null);
        spec.goal = format!("Review {i}");
        t.command(None, Action::Create { spec }).unwrap();
        ids.push(t.step(Action::Drop, Status::Dropped).await.id);
    }
    let recent = t.rt.bmad_tasks(&t.ws, &t.room).unwrap();
    assert_eq!(recent.len(), 11);
    let before = &recent.last().unwrap().id;
    t.create(Flow::Review, Value::Null);
    let active = t.current();
    let page = t.rt.bmad_history(&t.ws, &t.room, before).unwrap();
    assert_eq!(page.entries.len(), 20);
    assert!(page.more);
    assert_eq!(page.entries[0].goal, "Review 20");
    let last =
        t.rt.bmad_history(&t.ws, &t.room, &page.entries.last().unwrap().id)
            .unwrap();
    assert_eq!(last.entries.len(), 1);
    assert!(!last.more);
    assert_eq!(last.entries[0].id, ids[0]);
    let oldest = t.rt.bmad_archived_task(&t.ws, &t.room, &ids[0]).unwrap();
    assert_eq!(oldest.spec.goal, "Review 0");
    assert!(t.rt.bmad_archived_task(&t.ws, &t.room, &active.id).is_err());
    assert!(t
        .rt
        .bmad_history(&t.ws, "other", before)
        .unwrap()
        .entries
        .is_empty());
    assert!(t.rt.bmad_archived_task(&t.ws, "other", &ids[0]).is_err());
    assert!(t.command(Some(&oldest), Action::Start).is_err());
    assert_eq!(t.current().id, active.id);
}

#[tokio::test]
async fn incompatible_provider_cannot_create_a_linked_task() {
    let t = Trial::with_provider("openai", |_, p| {
        p.kind = airoom_core::models::ProviderKind::AgyCli
    })
    .await;
    let spec = t.spec(Flow::Review, json!({"plugin":"hardware","path":"Board.kicad_pro","revision":"a".repeat(64),"checks":["ERC"]}));
    let err = t.command(None, Action::Create { spec }).unwrap_err();
    assert!(
        err.to_string().contains("Use API, Codex or Claude"),
        "{err}"
    );
    assert!(t.rt.bmad_tasks(&t.ws, &t.room).unwrap().is_empty());
    t.create(Flow::Review, Value::Null);
}

#[tokio::test]
#[ignore = "requires signed hardware with shared rail inputs and AIROOM_BMAD_RAIL_FIXTURES"]
async fn shared_voltage_is_checked_without_requiring_a_full_power_audit() {
    let base = std::path::PathBuf::from(std::env::var_os("AIROOM_BMAD_RAIL_FIXTURES").unwrap());
    for (dir, fixture, key, name) in [
        ("i2c", "schematic/design", "i2c", "I2C"),
        ("fet", "work/design", "mosfet", "MOSFET"),
    ] {
        let t = Trial::setup().await;
        support::install(&t.rt, "hardware");
        let src = base.join(dir);
        for e in fs::read_dir(src.join(fixture)).unwrap().flatten() {
            if e.file_type().unwrap().is_file() {
                fs::copy(e.path(), t._temp.path().join("work").join(e.file_name())).unwrap();
            }
        }
        let path = "G431Control.kicad_pro";
        let rev = t.query(json!({"action":"inspect","path":path})).await["revision"].clone();
        let plan: Value =
            serde_json::from_slice(&fs::read(src.join("plan.json")).unwrap()).unwrap();
        let inputs = json!({(key):plan[key],"power":plan["power"]});
        let spec = |data: &Value, checks: Value| {
            t.spec(Flow::Fix,json!({"plugin":"hardware","path":path,"revision":rev,"checks":checks,"inputs":data.to_string()}))
        };
        assert!(t
            .command(
                None,
                Action::Create {
                    spec: spec(&inputs, json!(["ERC"]))
                }
            )
            .is_err());
        t.command(
            None,
            Action::Create {
                spec: spec(&json!({(key):plan[key]}), json!([name])),
            },
        )
        .unwrap();
        t.step(Action::Start, Status::Blocked).await;
        t.step(
            Action::Edit {
                spec: spec(&inputs, json!([name, "Power"])),
            },
            Status::Ready,
        )
        .await;
        t.step(Action::Start, Status::Blocked).await;
        t.step(
            Action::Edit {
                spec: spec(&inputs, json!([name])),
            },
            Status::Ready,
        )
        .await;
        let ready = t.step(Action::Start, Status::Acceptance).await;
        let records = ready
            .extension_records
            .iter()
            .filter(|r| r.task_revision == ready.revision)
            .collect::<Vec<_>>();
        assert_eq!(records.len(), 2);
        for r in records {
            assert_eq!(r.checks, [name]);
            assert_eq!(r.outcome, Outcome::Clear);
            assert_eq!(r.input_snapshot, inputs.to_string());
            assert!(r.result["powerRevision"].is_string());
        }
        t.step(
            Action::Save {
                evidence: vec!["Reviewed".into()],
            },
            Status::Acceptance,
        )
        .await;
        t.step(Action::Accept, Status::Done).await;
        let saved = t.rt.bmad_archived_task(&t.ws, &t.room, &ready.id).unwrap();
        assert_eq!(saved.evidence, ["Reviewed"]);
        assert_eq!(saved.extension_records.len(), ready.extension_records.len());
    }
}
