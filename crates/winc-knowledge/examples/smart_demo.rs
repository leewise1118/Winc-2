//! Run a real local import and chat-completions round trip with entirely
//! fictional input. Refuse to reuse a directory or a live knowledge store.
//! cargo run -p winc-knowledge --example smart_demo -- target/winc-smart-demo
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::atomic::AtomicBool,
    thread,
};
use winc_knowledge::{Article, Decision, SmartScope, SmartSettings, Store, WorkKind, curation};

fn service() -> (String, thread::JoinHandle<()>) {
    let socket = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let endpoint = format!(
        "http://{}/v1/chat/completions",
        socket.local_addr().unwrap()
    );
    let handle = thread::spawn(move || {
        for i in 0..4 {
            let (mut stream, _) = socket.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(6)))
                .unwrap();
            let mut input = BufReader::new(&stream);
            let mut size = 0;
            for line in input.by_ref().lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length: ") {
                    size = v.parse().unwrap();
                }
            }
            assert!(size > 0 && size < 128_000);
            let mut bytes = vec![0; size];
            input.read_exact(&mut bytes).unwrap();
            let envelope: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(envelope["model"], "local-fixture");
            let request: Value =
                serde_json::from_str(envelope["messages"][1]["content"].as_str().unwrap()).unwrap();
            let rows = request["activities"].as_array().unwrap();
            assert_eq!(rows.len(), 1);
            let source = rows[0]["id"].as_u64().unwrap();
            let doc = &request["articles"][0];
            let (article, title, body, reason) = match i {
                0 => (
                    doc["id"].as_u64().unwrap(),
                    "大图缩放回归指南",
                    "保持同一张样图、同一起始视口和缩放中心。连续运行三轮，分别记录帧耗时和异常帧。",
                    "样图相同仍不足以保证对照公平。建议补上视口条件和采样轮次。",
                ),
                1 | 2 => (
                    doc["id"].as_u64().unwrap(),
                    "大图缩放回归指南",
                    "固定样图和显卡驱动。先执行一次预热，再单独统计稳定帧，另列首帧耗时。",
                    "后续讨论提出预热方案。请对照已有建议，决定是否同时保留首帧和稳定帧。",
                ),
                _ => (
                    0,
                    "高分屏下如何核对鼠标落点",
                    "先记录事件时刻的逻辑坐标，再对照绘制时的物理像素。切换显示器后核对像素比例和窗口原点。",
                    "来自独立的输入检查记录，建议在双屏设备复测。",
                ),
            };
            let content = json!({"candidates":[{"article":article,"title":title,"body":body,
                "tags":["回归测试"],"sources":[source],"reason":reason}]})
            .to_string();
            let payload=json!({"choices":[{"message":{"role":"assistant","content":content},"finish_reason":"stop"}]}).to_string();
            let status = if i == 1 { "503 Unavailable" } else { "200 OK" };
            write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
        }
    });
    (endpoint, handle)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root =
        std::env::current_dir()?.join(std::env::args_os().nth(1).ok_or("请指定全新体验目录")?);
    fs::create_dir(&root)?;
    let data = root.join("data");
    fs::create_dir(&data)?;
    for file in ["config.json", "state.json"] {
        fs::write(data.join(file), "{}\n")?;
    }
    fs::write(
        root.join("start.cmd"),
        include_str!("portable/start.cmd")
            .replace("\r\n", "\n")
            .replace('\n', "\r\n"),
    )?;
    fs::write(root.join("start.py"), include_str!("portable/start.py"))?;
    let store = Store::open(data.join("knowledge"))?;
    let export = root.join("conversations.json");
    let (endpoint, service) = service();
    let config = store.update(|s| {
        let project = s.add_project("图形引擎 · 演练", WorkKind::Company)?;
        s.save_article(
            Article {
                project,
                title: "大图缩放回归指南".into(),
                body: "在同一张图纸中运行一次缩放，记录帧耗时。".into(),
                tags: vec!["性能".into()],
                verified: true,
                ..Default::default()
            },
            0,
        )?;
        let mut cfg = SmartSettings {
            projects: vec![project],
            unbound_project: project,
            native: false,
            model: "local-fixture".into(),
            endpoint,
            ..Default::default()
        };
        cfg.sources[4] = true;
        cfg.source_paths[4] = export.to_string_lossy().to_string();
        curation::configure(s, cfg.clone(), winc_knowledge::now())?;
        cfg.enabled = true;
        curation::configure(s, cfg.clone(), winc_knowledge::now())?;
        Ok(cfg)
    })?;
    let lines = [
        "缩放复测固定视口和缩放中心，用同一样图连续跑三次。",
        "补充一轮预热，将首帧与稳定帧分开统计。",
        "双屏的鼠标落点偏移，排查逻辑坐标与物理像素的转换。",
    ];
    let mut report = Vec::new();
    for (round, count, error) in [
        ("首次采集", 1, false),
        ("原样重跑", 1, false),
        ("续聊时模型离线", 2, true),
        ("恢复后重试", 2, false),
        ("补充新问题", 3, false),
    ] {
        let body = json!([{"conversation_id":"fixture-session","current_node":"u","mapping":{
            "u":{"parent":null,"message":{"author":{"role":"user"},"content":{"content_type":"text","parts":&lines[..count]}}}}}]);
        fs::write(&export, body.to_string())?;
        let result = curation::execute(
            &store,
            &config,
            SmartScope::Incremental,
            false,
            &AtomicBool::default(),
            |_| {},
            || unreachable!(),
        );
        assert_eq!(result.is_err(), error, "{result:?}");
        let line = format!("{round}　{}", result.unwrap_or_else(|v| v));
        println!("{line}");
        report.push(line);
    }
    service.join().unwrap();
    // Leave an offline library. Verify the exact state that the user reopens,
    // including the ability to review even with model access turned off.
    store.update(|s| {
        s.smart_config.enabled = false;
        s.smart_config.endpoint.clear();
        s.smart_config.model.clear();
        Ok(())
    })?;
    let mut trial = store.load()?;
    assert!(!trial.smart_config.enabled && !trial.smart_config.scheduled);
    assert_eq!(trial.smart_history.len(), 5);
    assert_eq!(
        (
            trial.activities.len(),
            trial.articles.len(),
            trial.candidates.len()
        ),
        (3, 1, 3)
    );
    assert!(
        trial
            .candidates
            .iter()
            .all(|c| c.decision == Decision::Pending)
    );
    assert!(trial.candidates[1].reason.contains("冲突"));
    trial.accept(trial.candidates[0].id)?;
    assert!(trial.accept(trial.candidates[1].id).is_err());
    trial.accept(trial.candidates[2].id)?;
    let result = format!(
        "# Winc 智能整理体验

体验库有一篇示例文章和三条待审核建议。全部使用虚构资料，无需连接模型。

1. 按 Ctrl+Alt+W 展开工作区，点顶部「知识库」。
2. 点「智能整理」右侧箭头，选「整理历史」。第三轮模拟服务中断，第四轮重试成功。
3. 点「记忆审核」，对照两条缩放建议。接受其中一条后，另一条需要重新核对。
4. 选中「高分屏下如何核对鼠标落点」，体验从会话新建一篇文章。

## 本次模拟结果

- {}

## 使用自己的模型

模拟服务已退出，发送与定时均已关闭。正式使用前请先核对资料范围。
从「智能整理」右侧菜单进入「智能整理设置」，配置模型、来源及授权项目。
授权后点主按钮即可增量整理。也可以选择每天、每周五或月末，在指定时间运行。
",
        report.join("\n- ")
    );
    fs::write(root.join("start.md"), result)?;
    Ok(())
}
