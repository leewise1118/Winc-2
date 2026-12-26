//! Create an isolated portable Windows fixture. Never open an existing profile.
//! cargo run -p winc-knowledge --example demo -- target/winc-knowledge-demo
use std::{fs, path::PathBuf};
use winc_knowledge::{Activity, Article, Candidate, State, Store, WorkKind, today};

fn sample(s: &mut State) -> Result<(), String> {
    let project = s.add_project("ZWCAD · 示例", WorkKind::Company)?;
    let personal = s.add_project("个人工具 · 示例", WorkKind::Personal)?;
    let mut ids = Vec::new();
    for (time, text, minutes, confirmed, result) in [
        (
            "09:00",
            "大图缩放卡顿排查",
            60,
            true,
            "完成问题复现，待补帧耗时数据",
        ),
        (
            "10:10",
            "回复客户图纸问题，约 15 分钟，等对方复测",
            0,
            false,
            "",
        ),
        (
            "14:00",
            "在 2027 分支验证缩放修复",
            75,
            true,
            "完成固定视口下的回归，等待验收",
        ),
        ("15:30", "参加图形模块评审", 0, false, ""),
        ("18:30", "整理个人 Markdown 工具", 30, true, ""),
    ] {
        let own = time == "18:30";
        ids.push(s.save_activity(Activity {
            text: text.into(),
            time: time.into(),
            day: today(),
            minutes,
            confirmed,
            reviewed: confirmed,
            task: if time == "15:30" {
                String::new()
            } else if own {
                "TOOL-8".into()
            } else {
                "CAD-1842".into()
            },
            project: if own { personal } else { project },
            result: result.into(),
            contribution: if confirmed && !own {
                "搭建复现步骤，记录对比结果".into()
            } else {
                String::new()
            },
            ..Activity::default()
        })?);
    }
    let body = "# 大图缩放回归指南\n\n比较两个构建的缩放性能时，先统一测试条件。\n\n## 复现步骤\n\n1. 打开同一份基准图纸。\n2. 使用默认视口。\n3. 重复同一组缩放操作，记录每帧耗时。\n\n## 需要保留的证据\n\n| 项目 | 记录内容 |\n| --- | --- |\n| 运行环境 | 构建号与驱动 |\n| 测试输入 | 图纸版本与操作序列 |\n| 结果 | 帧耗时分布与异常帧日志 |\n\n> 本地构建目录与临时参数留在各自工作区。";
    let id = s.save_article(
        Article {
            title: "大图缩放回归指南".into(),
            body: body.into(),
            project,
            verified: true,
            pinned: true,
            tags: vec!["性能".into(), "回归".into()],
            sources: vec![ids[0], ids[2]],
            ..Article::default()
        },
        0,
    )?;
    s.propose(Candidate {
        project,
        article: id,
        title: "大图缩放回归指南".into(),
        base_version: s.article(id).unwrap().version,
        body: body.replace("使用默认视口。", "锁定起始视口和缩放中心。"),
        reason: "复测前应固定起始视口，避免不同副本的显示设置干扰对比。".into(),
        sources: vec![ids[0], ids[2]],
        ..Candidate::default()
    })?;
    for (project, title, text, tag) in [
        (
            project,
            "年度合约",
            "# 年度合约\n\n- 缩放性能回归\n- 客户支持\n- 团队协作",
            "合约",
        ),
        (
            personal,
            "预览性能记录",
            "# 预览性能记录\n\n固定示例文本和字体大小，分别记录首次与重复排版时间。",
            "性能",
        ),
    ] {
        s.save_article(
            Article {
                project,
                title: title.into(),
                body: text.into(),
                protected: true,
                verified: true,
                no_ai: project == personal,
                tags: vec![tag.into()],
                ..Article::default()
            },
            0,
        )?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::args_os().nth(1).ok_or("请指定一个新建目录")?);
    fs::create_dir(&root)?;
    let data = root.join("data");
    fs::create_dir(&data)?;
    // The existing portable startup logic skips user profile import when either file exists.
    fs::write(data.join("config.json"), "{}\n")?;
    fs::write(data.join("state.json"), "{}\n")?;
    fs::write(
        root.join("start.cmd"),
        include_str!("portable/start.cmd")
            .replace("\r\n", "\n")
            .replace('\n', "\r\n"),
    )?;
    fs::write(root.join("start.py"), include_str!("portable/start.py"))?;
    fs::write(
        root.join("start.md"),
        include_str!("portable/start.md").replace("@DAY@", &today()),
    )?;
    let store = Store::open(data.join("knowledge"))?;
    store.update(sample)?;
    let s = store.load()?;
    assert_eq!(
        s.jira_minutes(&s.activities.iter().map(|a| a.id).collect::<Vec<_>>()),
        135
    );
    assert_eq!(s.search_articles("", 0, "性能").len(), 2);
    assert_eq!(s.candidates.len(), 1);
    let mut review = s.clone();
    let article = review.accept(s.candidates[0].id)?;
    assert!(
        review
            .article(article)
            .unwrap()
            .body
            .contains("锁定起始视口")
    );
    review.rollback(article)?;
    assert_eq!(
        review.article(article).unwrap().body,
        s.article(article).unwrap().body
    );
    let contract = s.articles.iter().find(|a| a.title == "年度合约").unwrap();
    let report = s.report(&today(), &today(), 0, contract.id)?;
    assert!(report.contains("CAD-1842") && !report.contains("TOOL-8"));
    println!(
        "{}  示例已验证，复制 winc.exe 到 {} 后可运行。",
        today(),
        root.display()
    );
    Ok(())
}
