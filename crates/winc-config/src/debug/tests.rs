use super::*;
use crate::Config;
use winc_backend::{Target, virtual_path};

fn parse(source: &str) -> (Vec<DebugConfig>, Vec<ConfigProblem>) {
    parse_debug_configs(Path::new("debug.json"), source)
}

fn launch() -> DebugConfig {
    let (configs, p) = parse(include_str!("../../debug.example.jsonc"));
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(configs.len(), 2);
    assert_eq!(configs[1].request, DebugRequest::Attach);
    assert_eq!(configs[1].pid, None);
    configs[0].clone()
}

#[test]
fn jsonc_keeps_valid_entries_and_reports_exact_location() {
    let (configs, p) = parse(
        r#"{
  // launch requires an executable
  "configurations":[
    {"name":"missing","type":"lldb-dap","request":"launch"},
    {"name":"ok","type":"lldb-dap","request":"attach","pid":42,},
    {"name":"bad","type":"lldb-dap","request":"attach","args":[3]},
    {"name":"ok","type":"lldb-dap","request":"attach"},
    {"name":"typo","type":"lldb-dap","request":"launch","program":"a","stpOnEntry":true},
  ],
}"#,
    );
    assert_eq!(configs.len(), 1);
    assert_eq!(configs[0].pid, Some(42));
    assert_eq!(configs[0].arguments().get("pid"), Some(&Json::Number(42.0)));
    assert_eq!(p.len(), 4, "{p:?}");
    assert_eq!(p[0].line, 4);
    assert!(p[0].field.ends_with("program"));
    assert_eq!(p[1].line, 6);
    assert!(p[1].column > 50);
    assert!(p[3].message.contains("stopOnEntry"), "{p:?}");
}

#[test]
fn lldb_environment_preserves_empty_and_literal_values() {
    let mut cfg = launch();
    cfg.env = vec![("A".into(), "x=y z".into()), ("B".into(), String::new())];
    assert_eq!(
        cfg.arguments().get("env"),
        Some(&Json::Array(vec![
            Json::String("A=x=y z".into()),
            Json::String("B=".into())
        ]))
    );
}

#[test]
fn invalid_items_never_launch() {
    for item in [
        r#""request":"attach","pid":-1"#,
        r#""request":"attach","pid":0"#,
        r#""request":"attach","pid":4294967296"#,
        r#""request":"attach","pid":1.2"#,
        r#""request":"launch","program":"x","pid":42"#,
        r#""request":"launch","program":"" "#,
        r#""request":"restart","program":"x""#,
        r#""request":"attach","args":["bad\u0000"]"#,
        r#""request":"attach","preRunCommands":[false]"#,
        r#""request":"attach","env":{"BAD=NAME":"v"}"#,
        r#""request":"attach","console":"external""#,
        r#""request":"attach","stopOnEntry":1"#,
    ] {
        let source = format!(r#"{{"configurations":[{{"name":"bad","type":"lldb-dap",{item}}}]}}"#);
        let (configs, p) = parse(&source);
        assert!(configs.is_empty() && !p.is_empty(), "{source}");
    }
    for source in ["{}", r#"{"configurations":{}}"#, "{\n!}"] {
        let (configs, p) = parse(source);
        assert!(configs.is_empty() && !p.is_empty());
    }
}

#[test]
fn windows_ssh_paths_preserve_drives_and_shares() {
    use super::expand::windows_debug_path;
    for (root, value, expected) in [
        ("/C:/Work/dir", r"..\bin\demo.exe", "/C:/Work/bin/demo.exe"),
        ("/C:/Work", r"D:\Tools\demo.exe", "/D:/Tools/demo.exe"),
        ("/C:/Work", "../../bin", "/C:/bin"),
        ("/UNC/host/share", "../demo.exe", "/UNC/host/share/demo.exe"),
    ] {
        assert_eq!(
            windows_debug_path(root.as_bytes(), value).unwrap(),
            expected.as_bytes()
        );
    }
    assert!(windows_debug_path(b"/C:/Work", "D:foo").is_err());
}

#[test]
fn expand_remote_paths_without_local_access_or_recursive_substitution() {
    let host = Target::new("sample").unwrap();
    let root = virtual_path(&host, b"/tmp/work space");
    let file = virtual_path(&host, b"/tmp/work space/src/${file}.test.cpp");
    let mut cfg = launch();
    cfg.cwd = Some("build/../out".into());
    cfg.program = Some("bin/${fileBasenameNoExtension}".into());
    cfg.args = vec!["${file}".into(), "${fileDirname}".into()];
    cfg.env = vec![("ROOT".into(), "${workspaceFolder}".into())];
    cfg.init_commands = vec!["target ${fileBasename}".into()];
    cfg.pre_run_commands = vec!["script ${workspaceFolderBasename}".into()];
    let resolved = cfg.expand(&root, Some(&file)).unwrap();
    assert_eq!(resolved.cwd.as_deref(), Some("/tmp/work space/out"));
    assert_eq!(
        resolved.program.as_deref(),
        Some("/tmp/work space/bin/${file}.test")
    );
    assert_eq!(
        resolved.args,
        [
            "/tmp/work space/src/${file}.test.cpp",
            "/tmp/work space/src"
        ]
    );
    assert_eq!(resolved.env[0].1, "/tmp/work space");
    assert_eq!(resolved.init_commands[0], "target ${file}.test.cpp");
    assert_eq!(resolved.pre_run_commands[0], "script work space");
    assert!(cfg.expand(&root, None).is_err());
    assert!(cfg.expand(&root, Some(Path::new("local.cpp"))).is_err());
    cfg.program = Some("${unknown}".into());
    assert!(cfg.expand(&root, Some(&file)).is_err());
}

#[test]
fn local_paths_and_attach_names() {
    let root = std::env::current_dir().unwrap();
    let mut cfg = launch();
    cfg.program = Some("./Cargo.toml".into());
    let local = cfg.expand(&root, None).unwrap();
    assert_eq!(
        local.program.as_deref(),
        crate::files::canonicalize("Cargo.toml").unwrap().to_str()
    );
    cfg.request = DebugRequest::Attach;
    cfg.program = Some("server".into());
    assert_eq!(
        cfg.expand(&root, None).unwrap().program.as_deref(),
        Some("server")
    );
    let binary = std::env::current_exe().unwrap();
    assert_eq!(
        find_lldb_dap(binary.to_str()),
        Some(crate::files::canonicalize(binary).unwrap())
    );
    assert!(find_lldb_dap(Some("does-not-exist-for-winc-test")).is_none());
}

#[test]
fn approval_tracks_execution_not_display_names() {
    let mut cfg = launch();
    cfg.args = vec!["ab".into(), "c".into()];
    let id = cfg.approval();
    cfg.name = "renamed".into();
    assert_eq!(id, cfg.approval());
    for change in [
        (|c: &mut DebugConfig| c.args = vec!["a".into(), "bc".into()]) as fn(&mut DebugConfig),
        |c| c.env.push(("A".into(), "B".into())),
        |c| c.program = Some("new".into()),
        |c| c.cwd = Some("new".into()),
        |c| c.request = DebugRequest::Attach,
        |c| c.pid = Some(4),
        |c| c.adapter_type = "other".into(),
        |c| c.init_commands.push("bt".into()),
        |c| c.pre_run_commands.push("bt".into()),
        |c| c.stop_on_entry = true,
        |c| c.console = DebugConsole::IntegratedTerminal,
    ] {
        let mut changed = cfg.clone();
        change(&mut changed);
        assert_ne!(id, changed.approval());
    }
}

#[test]
fn adapter_is_user_only() {
    let source = r#"{"debug":{"lldbDapPath":"C:/LLVM/bin/lldb-dap.exe"}}"#;
    let (user, p) = Config::parse(source);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(
        user.lldb_dap_path.as_deref(),
        Some("C:/LLVM/bin/lldb-dap.exe")
    );
    let (project, p) = Config::parse_at(Path::new("config.json"), source, true);
    assert!(!p.is_empty());
    assert!(project.and_then(|c| c.lldb_dap_path).is_none());
}

#[test]
fn creates_once_and_loads_through_backend() {
    let root = std::env::temp_dir().join(format!(
        "winc-debug-config-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    assert_eq!(load_debug_configs(&root), Default::default());
    assert!(create_debug_configs(&root).unwrap());
    let (configs, p) = load_debug_configs(&root);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(configs.len(), 2);
    let path = debug_configs_path(&root);
    fs::write(&path, b"{}").unwrap();
    assert!(!create_debug_configs(&root).unwrap());
    assert_eq!(fs::read_to_string(path).unwrap(), "{}");
    fs::remove_all(root).unwrap();
}

#[test]
fn approval_is_scoped_to_project_and_name() {
    let root = Path::new("project");
    let mut cfg = launch();
    let key = cfg.approval_key(root);
    for name in ["../project", "C:\\system", "/tmp", "./", "中文"] {
        cfg.name = name.into();
        let scoped = cfg.approval_key(root);
        assert_eq!(scoped.parent(), Some(debug_configs_path(root).as_path()));
        assert_ne!(key, scoped);
    }
}

#[cfg(windows)]
#[test]
fn wsl_debug_paths_are_native_and_never_cross_distributions() {
    let mut from_root = launch();
    from_root.program = Some("${workspaceFolder}/bin/demo".into());
    from_root.cwd = Some(r"${fileDirname}\tmp".into());
    let from_root = from_root
        .expand(
            Path::new(r"\\wsl$\Ubuntu\"),
            Some(Path::new(r"\\wsl$\Ubuntu\demo.cpp")),
        )
        .unwrap();
    assert_eq!(from_root.program.as_deref(), Some("/bin/demo"));
    assert_eq!(from_root.cwd.as_deref(), Some("/tmp"));

    let root = Path::new(r"\\?\UNC\WSL$\Ubuntu\home\dev\my project");
    let file = Path::new(r"\\wsl.localhost\UBUNTU\home\dev\my project\src\hello.cpp");
    let mut cfg = launch();
    cfg.program = Some(r"${workspaceFolder}\out\${fileBasenameNoExtension}".into());
    cfg.cwd = Some("./obj/../build".into());
    cfg.args = vec!["${file}".into(), "${fileDirname}".into()];
    cfg.env = vec![("PROJECT".into(), "${workspaceFolderBasename}".into())];
    let expanded = cfg.expand(root, Some(file)).unwrap();
    assert_eq!(
        expanded.program.as_deref(),
        Some("/home/dev/my project/out/hello")
    );
    assert_eq!(expanded.cwd.as_deref(), Some("/home/dev/my project/build"));
    assert_eq!(
        expanded.args,
        [
            "/home/dev/my project/src/hello.cpp",
            "/home/dev/my project/src"
        ]
    );
    assert_eq!(expanded.env[0].1, "my project");
    for other in [r"\\wsl$\Debian\hello.cpp", r"C:\hello.cpp"] {
        assert!(cfg.expand(root, Some(Path::new(other))).is_err());
    }
    cfg.program = Some("/usr/local/bin/example".into());
    cfg.cwd = None;
    let expanded = cfg.expand(root, Some(file)).unwrap();
    assert_eq!(expanded.program.as_deref(), Some("/usr/local/bin/example"));
    assert_eq!(expanded.cwd.as_deref(), Some("/home/dev/my project"));
    for other in [
        r"\\wsl$\Debian\usr\bin\example",
        r"\\other\share\bin",
        r"C:\hello.exe",
    ] {
        cfg.program = Some(other.into());
        assert!(cfg.expand(root, Some(file)).is_err());
    }
}
