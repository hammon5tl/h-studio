//! Real engine coverage without rebuilding or replacing the desktop executable.
use crate::{settings, CoreState};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn memory_protection_profiles_apply_to_a_live_provider_and_real_generation() {
    use settings::MemoryProtectionMode;
    let model = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").expect("H_STUDIO_TEST_MODEL"))
        .canonicalize().unwrap();
    let data = std::env::temp_dir().join(format!("hstudio-memory-profile-native-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(data.join("models")).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let mut configuration = settings::Settings {
        api_port:port, device:std::env::var("H_STUDIO_TEST_DEVICE").unwrap_or_else(|_| "none".into()),
        context_size:settings::AUTO_CONTEXT, gpu_layers:"auto".into(),
        model_directories:vec![data.join("models").to_string_lossy().into_owned()], download_directory:data.join("models").to_string_lossy().into_owned(),
        memory_protection_mode:MemoryProtectionMode::Balanced,
        // These are valid stored values but unusable for this machine. A
        // preset must ignore them before starting the engine or fitting models.
        memory_reserve_mib:1_048_576, runner_memory_limit_mib:1_048_576,
        vram_reserve_mib:1_048_576, runner_vram_limit_mib:1_048_576,
        model_profiles:vec![settings::ModelProfile {id:"fixture".into(),api_alias:"fixture".into(),
            model_path:model.to_string_lossy().into_owned(),..Default::default()}],
        ..Default::default()
    };
    settings::save(&data.join("settings.json"), &configuration).unwrap();
    struct Cleanup {core:CoreState, data:PathBuf}
    impl Drop for Cleanup {fn drop(&mut self) {let _=self.core.stop_runner();let _=std::fs::remove_dir_all(&self.data);}}
    let fixture = Cleanup {core:CoreState::new(data.clone(),resources).unwrap(),data};
    fixture.core.start_runner().unwrap();
    let endpoint = fixture.core.endpoint().unwrap();
    let pid = fixture.core.runner.lock().unwrap().child.as_ref().unwrap().id();
    tokio::time::timeout(Duration::from_secs(30),async {
        loop {
            if fixture.core.client.get(format!("{endpoint}/health")).send().await.is_ok_and(|response| response.status().is_success()) {break;}
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await.unwrap();
    for mode in [MemoryProtectionMode::Balanced,MemoryProtectionMode::Strict,MemoryProtectionMode::Relaxed,
        MemoryProtectionMode::Custom,MemoryProtectionMode::Off,MemoryProtectionMode::Balanced] {
        configuration.memory_protection_mode = mode;
        if mode == MemoryProtectionMode::Custom {
            configuration.memory_reserve_mib = 512;
            configuration.runner_memory_limit_mib = 8192;
            configuration.vram_reserve_mib = 512;
            configuration.runner_vram_limit_mib = 4096;
        } else {
            configuration.memory_reserve_mib = 1_048_576;
            configuration.runner_memory_limit_mib = 1_048_576;
            configuration.vram_reserve_mib = 1_048_576;
            configuration.runner_vram_limit_mib = 1_048_576;
        }
        fixture.core.persist_settings(configuration.clone()).unwrap();
        assert_eq!(fixture.core.settings_snapshot().unwrap().memory_protection_mode, mode);
        assert_eq!(settings::load(&fixture.core.data_dir.join("settings.json")).unwrap(), configuration);
        assert_eq!(fixture.core.runner.lock().unwrap().child.as_ref().unwrap().id(), pid,
            "Changing a memory profile must keep the same provider process");
        if let Err(error) = crate::provider_control::change(fixture.core.clone(), "fixture".into(), true).await {
            // Strict can leave too little headroom on a busy host. Reject
            // the load while keeping the selected mode and provider online.
            assert!(mode == MemoryProtectionMode::Strict && error.starts_with("Not enough available RAM"),
                "Unexpected {} profile load failure: {error}", mode.as_str());
            let models = crate::provider_control::models(&fixture.core).await.unwrap();
            assert_eq!(models["models"][0]["state"], "unloaded");
            assert_eq!(fixture.core.runner.lock().unwrap().child.as_ref().unwrap().id(), pid);
            eprintln!("Native Strict profile: load refused under current RAM pressure");
            continue;
        }
        let response = fixture.core.client.post(format!("{endpoint}/v1/chat/completions"))
            .json(&json!({"model":"fixture","messages":[{"role":"user","content":"Say hello in one short sentence."}],"max_tokens":8,"stream":false}))
            .timeout(Duration::from_secs(120)).send().await.unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        assert!(status.is_success(),"{}: {body}",mode.as_str());
        assert!(body["choices"][0]["message"]["content"].as_str().is_some_and(|text| !text.trim().is_empty()));
        assert!(fixture.core.is_runner_running());
        crate::provider_control::change(fixture.core.clone(),"fixture".into(),false).await.unwrap();
        eprintln!("Native memory profile {}: saved, loaded, generated, unloaded; provider PID preserved",mode.as_str());
    }
}

#[tokio::test]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn empty_provider_transitions_to_first_profile_without_loading_until_requested() {
    let model = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").expect("H_STUDIO_TEST_MODEL")).canonicalize().unwrap();
    let root = std::env::temp_dir().join(format!("hstudio-native-model-configuration-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("models")).unwrap();
    let root = root.canonicalize().unwrap();
    let models = root.join("models");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let state = CoreState::new(root.join("data"), resources).unwrap();
    struct Cleanup { state:CoreState, root:PathBuf }
    impl Drop for Cleanup { fn drop(&mut self) { let _=self.state.stop_runner(); let _=std::fs::remove_dir_all(&self.root); } }
    let _cleanup = Cleanup { state:state.clone(), root:root.clone() };
    let mut configuration = state.settings_snapshot().unwrap();
    configuration.api_port=port; configuration.context_size=2048; configuration.gpu_layers="0".into(); configuration.device="none".into();
    configuration.model_idle_timeout_seconds=300;
    configuration.memory_protection_mode=crate::settings::MemoryProtectionMode::Off;
    configuration.model_directories=vec![models.to_string_lossy().into()];
    configuration.download_directory=models.to_string_lossy().into();
    configuration.chat=crate::settings::ChatSettings { project_files:false,edit_files:false,shell:false,internet:false,skills:false,integrations:false,..Default::default() };
    state.persist_settings(configuration).unwrap(); state.start_runner().unwrap();
    assert!(state.runner.lock().unwrap().child.is_none());
    let path=models.join("model.gguf"); std::fs::copy(model,&path).unwrap();
    state.scan().unwrap();
    let mut configuration=state.settings_snapshot().unwrap();
    // Identity/visibility checks must not depend on stochastic long answers
    // from a 135M fixture model. Keep real generation, but sample greedily.
    configuration.model_profiles.iter_mut().find(|p|p.model_path==path.to_string_lossy()).unwrap().temperature=Some(0.0);
    state.persist_settings(configuration).unwrap();
    let configuration=state.settings_snapshot().unwrap();
    let profile=configuration.model_profiles.iter().find(|p|p.model_path==path.to_string_lossy()).unwrap().clone();
    assert!(profile.is_default);
    let base=state.endpoint().unwrap();
    let pid=state.runner.lock().unwrap().child.as_ref().unwrap().id();
    let manager=std::sync::Arc::new(crate::agent::AgentManager::new(&state.data_dir).unwrap());
    let chat=manager.create_selection_with_profile(String::new(),profile.api_alias.clone(),None,Some(profile.id.clone())).unwrap();
    let controls=crate::provider_control::models(&state).await.unwrap();
    assert_eq!(controls["models"][0]["state"],"unloaded","discovery and selection must never activate a model");
    let request=json!({"model":profile.api_alias,"messages":[{"role":"user","content":"Say hello."}],"max_tokens":8,"stream":false});
    let response=state.client.post(format!("{base}/v1/chat/completions")).json(&request)
        .timeout(Duration::from_secs(120)).send().await.unwrap();
    let status=response.status(); let body:Value=response.json().await.unwrap();
    assert!(status.is_success(),"{status}: {body}");
    let mut hidden=state.settings_snapshot().unwrap();hidden.model_profiles[0].enabled=false;
    state.persist_settings(hidden).unwrap();
    let public:Value=state.client.get(format!("{base}/v1/models")).send().await.unwrap().json().await.unwrap();
    assert!(public["data"].as_array().unwrap().is_empty());
    assert_eq!(state.client.post(format!("{base}/v1/chat/completions")).json(&request).send().await.unwrap().status(),reqwest::StatusCode::NOT_FOUND);
    assert_eq!(state.runner.lock().unwrap().child.as_ref().unwrap().id(),pid);
    assert_eq!(crate::provider_control::models(&state).await.unwrap()["models"][0]["state"],"loaded","API visibility cannot unload a local model");
    assert!(matches!(state.runner_status().await.phase, crate::tray::Phase::Loaded),
        "Tray/control status must include loaded private models, not the public API catalog");
    let dashboard=state.snapshot().await.unwrap();
    let current=dashboard["models"].as_array().unwrap().iter().find(|row|row["id"]==profile.api_alias).unwrap();
    assert_eq!(current["state"],"loaded","private models remain visible to owner telemetry");
    assert_eq!(current["contextSize"],2048,"owner telemetry reports the loaded allocation");
    assert!(dashboard["metrics"]["totalGeneratedTokens"].as_f64().unwrap_or(0.0)>0.0,"private model metrics disappeared: {}",dashboard["metrics"]);
    assert_eq!(dashboard["runner"]["endpoint"],format!("{base}/v1"));
    assert!(dashboard["runner"].get("telemetryEndpoint").is_none());
    let forwarded=crate::service::test_dispatch(crate::service::TestControlState::new(state.clone(),true),crate::service::TestControlRequest {
        version:crate::service::TEST_IPC_VERSION,method:"get_snapshot".into(),params:json!({}),
    }).await.unwrap();
    assert!(forwarded["models"].as_array().unwrap().iter().any(|row|row["id"]==profile.api_alias && row["state"]=="loaded"));
    assert!(forwarded["metrics"]["totalGeneratedTokens"].as_f64().unwrap_or(0.0)>0.0);
    assert_eq!(forwarded["runner"]["endpoint"],format!("{base}/v1"));
    let mut headers=state.runner.lock().unwrap().model_control().unwrap().0.internal_headers();
    headers.insert(crate::model_api::PRIVATE_PROFILE_HEADER,profile.id.parse().unwrap());
    let client=state.client.clone();let request_base=base.clone();let private_alias=profile.api_alias.clone();
    let working=tokio::spawn(async move {
        client.post(format!("{request_base}/v1/chat/completions")).headers(headers).json(&json!({
            "model":private_alias,"messages":[{"role":"user","content":"Write x on each line."}],
            "grammar":"root ::= (\"x\\n\")+","max_tokens":1024,"t_max_predict_ms":2000,
            "ignore_eos":true,"temperature":0,"stream":false
        })).timeout(Duration::from_secs(120)).send().await.unwrap()
    });
    let mut observed_private_work=false;
    while !working.is_finished() {
        let progress=state.snapshot().await.unwrap();
        if progress["metrics"]["requestsProcessing"].as_f64().unwrap_or(0.0)>0.0
            && progress["slots"].as_array().unwrap().iter().any(|slot|slot["modelId"]==profile.api_alias&&slot["state"]=="processing") {
            assert!(progress["runner"]["mutation"]["busyAliases"].as_array().unwrap().iter().any(|alias|alias==&profile.api_alias));
            observed_private_work=true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let response=working.await.unwrap();let status=response.status();let output:Value=response.json().await.unwrap();
    assert!(status.is_success(),"{status}: {output}");
    assert!(observed_private_work,"Home must report in-progress private model inference");
    async fn complete(state:&CoreState,manager:&std::sync::Arc<crate::agent::AgentManager>,id:&str) -> crate::agent::AgentSession {
        crate::agent_commands::send_from_client(None,state,manager,id.into(),"Reply with exactly hello, then stop.".into(),None,None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(120),async {
            loop {let session=manager.get(id).unwrap();if session.status!="running"{break session;}tokio::time::sleep(Duration::from_millis(20)).await;}
        }).await.unwrap()
    }
    let completed=complete(&state,&manager,&chat.id).await;
    assert_eq!(completed.status,"idle","{:?}",completed.last_error);
    assert!(completed.messages.iter().any(|m|m.role=="assistant"&&!m.content.trim().is_empty()));
    let mut renamed=state.settings_snapshot().unwrap();renamed.model_profiles[0].api_alias="renamed-native-model".into();
    state.persist_settings(renamed).unwrap();
    let renamed_chat=complete(&state,&manager,&chat.id).await;
    assert_eq!(renamed_chat.status,"idle","{:?}",renamed_chat.last_error);
    assert_eq!(renamed_chat.profile_id.as_deref(),Some(profile.id.as_str()));
    assert_eq!(renamed_chat.profile_alias,"renamed-native-model");
    let mut variant=state.settings_snapshot().unwrap();let mut extra=variant.model_profiles[0].clone();
    extra.id="native-variant".into();extra.api_alias="native-variant".into();extra.is_default=false;variant.model_profiles.push(extra);
    state.persist_settings(variant).unwrap();
    let controls=crate::provider_control::models(&state).await.unwrap();
    assert_eq!(controls["models"].as_array().unwrap().iter().find(|row|row["id"]=="native-variant").unwrap()["state"],"unloaded");
    let mut without_variant=state.settings_snapshot().unwrap();without_variant.model_profiles.retain(|p|p.id!="native-variant");
    state.persist_settings(without_variant).unwrap();
    assert!(path.is_file(),"removing a variant must not remove shared model weights");
    assert_eq!(state.settings_snapshot().unwrap().model_profiles[0].id,profile.id);
    assert_eq!(state.runner.lock().unwrap().child.as_ref().unwrap().id(),pid);
    let private_alias = state.settings_snapshot().unwrap().model_profiles[0].api_alias.clone();
    crate::provider_control::change(state.clone(), private_alias, false).await.unwrap();
    assert!(matches!(state.runner_status().await.phase, crate::tray::Phase::Ready),
        "Releasing the private model must return the control/tray to Provider online");
    eprintln!("Native runtime: discovered without autoload; public inference; API off preserves loaded model; private hChat inference; alias rename preserves chat; variant deletion preserves weights and provider PID; private unload restores Ready");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn online_core_updates_thresholds_and_deletes_an_idle_mapped_model_without_losing_its_api() {
    let fixture = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").unwrap())
        .canonicalize()
        .unwrap();
    let root = std::env::temp_dir().join(format!("hstudio-online-core-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("models")).unwrap();
    let root = root.canonicalize().unwrap();
    let model = root.join("models/model.gguf");
    std::fs::copy(&fixture, &model).unwrap();
    let keep = root.join("models/keep.gguf");
    let header = crate::library::test_gguf_descriptor();
    std::fs::write(&keep, header).unwrap();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let mut state = CoreState::new(root.join("data"), resources).unwrap();
    state.downloads =
        std::sync::Arc::new(crate::downloads::Downloads::load(&state.data_dir).unwrap());
    let mut settings = state.settings_snapshot().unwrap();
    settings.api_port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    settings.context_size = 2048;
    settings.gpu_layers = "0".into();
    settings.model_directories = vec![root.join("models").to_string_lossy().into()];
    settings.download_directory = settings.model_directories[0].clone();
    state.persist_settings(settings.clone()).unwrap();
    state.start_runner().unwrap();
    let endpoint = state.endpoint().unwrap();
    settings.model_profiles.push(settings::ModelProfile {
        id: "live".into(),
        api_alias: "live".into(),
        model_path: model.to_string_lossy().into(),
        ..Default::default()
    });
    state.persist_settings(settings.clone()).unwrap();
    let pid = state.runner.lock().unwrap().child.as_ref().unwrap().id();
    let answer = state
        .client
        .post(format!("{endpoint}/v1/chat/completions"))
        .json(
            &json!({"model":"live","messages":[{"role":"user","content":"Hello"}],"max_tokens":8}),
        )
        .send()
        .await
        .unwrap();
    assert!(
        answer.status().is_success(),
        "{}",
        answer.text().await.unwrap()
    );
    answer.bytes().await.unwrap();
    tokio::time::sleep(Duration::from_millis(350)).await;
    // The same process and monitor apply safe memory changes while loaded.
    settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
    settings.memory_reserve_mib = 512;
    settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
    settings.runner_memory_limit_mib = 8192;
    settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
    settings.runner_vram_limit_mib = 16384;
    state.persist_settings(settings.clone()).unwrap();
    assert_eq!(
        state.runner.lock().unwrap().child.as_ref().unwrap().id(),
        pid
    );
    let models: Value = state
        .client
        .get(format!("{endpoint}/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models["data"][0]["h_studio"]["runtime"]["state"], "loaded");
    // Disabling is a real hot policy update, not just a desktop UI flag.
    let mut disabled = settings.clone();
    disabled.memory_protection_mode = crate::settings::MemoryProtectionMode::Off;
    disabled.memory_reserve_mib = 1048576;
    disabled.vram_reserve_mib = 1048576;
    state.persist_settings(disabled.clone()).unwrap();
    assert!(!state.settings_snapshot().unwrap().memory_protection_enabled());
    assert_eq!(state.runner.lock().unwrap().child.as_ref().unwrap().id(), pid);
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert!(state.is_runner_running());
    state.persist_settings(settings.clone()).unwrap();
    assert!(state.settings_snapshot().unwrap().memory_protection_enabled());
    assert_eq!(state.runner.lock().unwrap().child.as_ref().unwrap().id(), pid);
    let before = state.settings_snapshot().unwrap();
    let mut impossible = before.clone();
    impossible.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
    impossible.memory_reserve_mib = 1048576;
    assert!(state.persist_settings(impossible).is_err());
    assert_eq!(state.settings_snapshot().unwrap(), before);
    assert_eq!(
        crate::settings::load(&state.data_dir.join("settings.json")).unwrap(),
        before
    );
    assert_eq!(
        state.runner.lock().unwrap().child.as_ref().unwrap().id(),
        pid
    );
    // Deleting draft weights clears their binding while preserving the
    // unrelated primary configuration and its stable identity.
    settings.model_profiles.push(settings::ModelProfile {
        id: "draft-user".into(),
        api_alias: "draft-user".into(),
        model_path: keep.to_string_lossy().into(),
        enabled: false,
        draft: Some(settings::DraftProfile {
            model_path: model.to_string_lossy().into(),
            ..Default::default()
        }),
        ..Default::default()
    });
    state.persist_settings(settings.clone()).unwrap();
    let scanned = state
        .scan()
        .unwrap()
        .into_iter()
        .find(|entry| entry.path == model.to_string_lossy())
        .unwrap();
    let delete_state = state.clone();
    tokio::task::spawn_blocking(move || {
        delete_state.delete_model(&scanned.id, scanned.size_bytes, scanned.modified_at)
    })
    .await
    .unwrap()
    .unwrap();
    assert!(!model.exists());
    assert!(keep.is_file());
    assert!(fixture.is_file());
    let remaining = state.settings_snapshot().unwrap().model_profiles;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "draft-user");
    assert!(remaining[0].draft.is_none());
    assert!(!remaining[0].enabled);
    assert!(state.is_runner_running());
    assert!(state.runner.lock().unwrap().child.is_none());
    let response = state
        .client
        .get(format!("{endpoint}/health"))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let models: Value = state
        .client
        .get(format!("{endpoint}/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models["data"], json!([]));
    state.stop_runner().unwrap();
    drop(state);
    std::fs::remove_dir_all(root).unwrap();
}
