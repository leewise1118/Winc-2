//! Self-hosted mock Agent.
use std::{env, io, process::Command};
use winc_config::Json;

fn main() {
    use std::{
        io::Read,
        net::{TcpListener, TcpStream},
        time::Duration,
    };
    if let Ok(addr) = env::var("TEST_DESCENDANT") {
        let _connection = TcpStream::connect(addr).unwrap();
        std::thread::sleep(Duration::from_secs(10));
        return;
    }
    if env::args().nth(1).as_deref() == Some("mock") {
        assert_eq!(env::var("MODE").unwrap(), "test");
        let mut descendant = Command::new(env::current_exe().unwrap())
            .env("TEST_DESCENDANT", env::var("LISTENER").unwrap())
            .spawn()
            .unwrap();
        let mut lines = io::stdin().lines();
        let mut read = || Json::parse(&lines.next().unwrap().unwrap()).unwrap();
        let init = read();
        assert_eq!(init.get("method").unwrap().as_str(), Some("initialize"));
        assert_eq!(
            init.get("params")
                .unwrap()
                .get("protocolVersion")
                .unwrap()
                .as_number(),
            Some(1.0)
        );
        println!(r#"{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}"#);
        let new = read();
        assert_eq!(new.get("method").unwrap().as_str(), Some("session/new"));
        assert_eq!(
            std::path::Path::new(
                new.get("params")
                    .unwrap()
                    .get("cwd")
                    .unwrap()
                    .as_str()
                    .unwrap()
            ),
            env::current_dir().unwrap()
        );
        println!(
            r#"{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"{}"}}}}"#,
            std::process::id()
        );
        descendant.wait().unwrap();
        return;
    }
    let home = env::current_dir().unwrap();
    let file = env::current_exe().unwrap();
    let root = env::temp_dir();
    for (workspace, active, expected) in [
        (Some(root.as_path()), Some(file.as_path()), root.as_path()),
        (None, Some(file.as_path()), file.parent().unwrap()),
        (None, None, home.as_path()),
    ] {
        let cwd = winc_acp::working_directory(workspace, active, &home);
        assert_eq!(cwd, expected);
        let mut client = winc_acp::Client::default();
        let executable = Json::String(file.to_str().unwrap().into()).compact();
        let (config, errors) = winc_config::Config::parse(&format!(
            r#"{{"agent":{{"defaultProfile":"mock","profiles":{{"mock":{{"command":{executable},"args":["mock"],"env":{{"MODE":"test"}}}}}}}}}}"#
        ));
        assert!(errors.is_empty(), "{errors:?}");
        let mut cmd = config.agent_command(None, false).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        cmd.env("LISTENER", listener.local_addr().unwrap().to_string());

        let id = client
            .open(&mut cmd, cwd)
            .map(str::to_owned)
            .unwrap_or_else(|e| panic!("{e} {}", client.stderr()));
        assert_eq!(
            client
                .open(&mut Command::new("must-never-run"), cwd)
                .unwrap(),
            id
        );
        let (mut connection, _) = listener.accept().unwrap();
        connection
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        drop(client);
        match connection.read(&mut [0]) {
            Ok(0) => {}
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
            other => panic!("agent descendant socket still open: {other:?}"),
        }
    }
}
