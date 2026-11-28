use super::*;

const PATIENCE: Duration = Duration::from_secs(30);

pub(super) struct Spawned(pub(super) Child);

impl Drop for Spawned {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Spawned {
    fn stopped(&mut self) -> String {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let mut stderr = String::new();
        if let Some(mut piped) = self.0.stderr.take() {
            piped.read_to_string(&mut stderr).expect("the stderr");
        }
        stderr
    }
}

pub(super) struct Serving {
    spawned: Spawned,
    pub(super) address: String,
}

impl Serving {
    fn asked(&self, host: &str, target: &str) -> (u16, String) {
        let to: SocketAddr = self.address.parse().expect("the address it printed");
        let mut stream = TcpStream::connect_timeout(&to, PATIENCE).expect("a connection");
        stream.set_read_timeout(Some(PATIENCE)).expect("a timeout");
        stream.set_write_timeout(Some(PATIENCE)).expect("a timeout");
        write!(
            stream,
            "GET {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        )
        .expect("a request");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("an answer");
        let (head, body) = answer.split_once("\r\n\r\n").expect("a head and a body");
        let status = head.split(' ').nth(1).and_then(|code| code.parse().ok());
        (status.expect("a status"), body.to_owned())
    }

    pub(super) fn get(&self, target: &str) -> (u16, String) {
        self.asked(&self.address, target)
    }

    pub(super) fn page(&self, target: &str) -> String {
        let (status, body) = self.get(target);
        assert_eq!(status, 200, "{target}: {body}");
        body
    }

    pub(super) fn running(&mut self) {
        let ended = self.spawned.0.try_wait().expect("a child to ask");
        assert_eq!(ended, None, "serve ended");
    }
}

impl Host {
    fn spawned(&self, args: &[&str]) -> Spawned {
        self.spawned_on(Stdio::null(), args)
    }

    pub(super) fn spawned_on(&self, stdin: Stdio, args: &[&str]) -> Spawned {
        let child = (self.program(&binary()))
            .current_dir(self.home())
            .args(args)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary runs");
        Spawned(child)
    }

    fn ends(&self, args: &[&str]) -> Ran {
        Host::ended(self.spawned(args), args)
    }

    pub(super) fn ended(mut spawned: Spawned, args: &[&str]) -> Ran {
        let deadline = Instant::now() + PATIENCE;
        let status = loop {
            if let Some(status) = spawned.0.try_wait().expect("a child to ask") {
                break status;
            }
            assert!(Instant::now() < deadline, "{args:?} is still running");
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut stdout = String::new();
        let mut piped = spawned.0.stdout.take().expect("a piped stdout");
        piped.read_to_string(&mut stdout).expect("the stdout");
        Ran {
            stdout,
            stderr: spawned.stopped(),
            code: status.code(),
        }
    }

    pub(super) fn serve(&self, rest: &[&str]) -> Serving {
        let line = [&["serve", "--bind", "127.0.0.1:0"], rest].concat();
        let mut spawned = self.spawned_on(Stdio::null(), &line);
        let stdout = spawned.0.stdout.take().expect("a piped stdout");
        let (line, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut first = String::new();
            let _ = BufReader::new(stdout).read_line(&mut first);
            let _ = line.send(first);
        });
        let printed = lines.recv_timeout(PATIENCE).unwrap_or_default();
        let address = (printed.strip_prefix("http://127.0.0.1:"))
            .and_then(|port| port.strip_suffix('\n'))
            .filter(|port| port.parse::<u16>().is_ok_and(|port| port != 0))
            .map(|port| format!("127.0.0.1:{port}"));
        let Some(address) = address else {
            panic!("serve printed {printed:?}: {}", spawned.stopped());
        };
        Serving { spawned, address }
    }
}

#[test]
fn serve_answers_the_home_a_topic_and_a_document_from_the_store() {
    let host = Host::stocked();
    let relay = host.json(&["show", "lantern/relay"]);
    let relay = relay["document"].as_str().expect("a document");
    let mut serving = host.serve(&[]);

    let home = serving.page("/");
    let lantern = ">lantern</a> <span class=\"label\">2 facts</span> \
                   <span class=\"label\">1 idea</span><div class=\"what\">A thing</div>";
    assert!(home.contains(lantern), "{home}");
    assert!(home.contains(">desk</a>"), "{home}");

    let topic = serving.page("/doc/lantern");
    assert!(topic.contains("<h1>lantern</h1>"), "{topic}");
    let row = format!("href=\"/doc/{relay}\">lantern/relay</a><div class=\"what\">Pin four</div>");
    assert!(topic.contains(&row), "{topic}");

    let document = serving.page("/doc/lantern/relay");
    assert!(document.contains("<h1>lantern/relay</h1>"), "{document}");
    assert!(
        document.contains("<p class=\"lead\">Pin four</p>"),
        "{document}"
    );
    assert_eq!(serving.page(&format!("/doc/{relay}")), document);

    serving.running();
    assert_eq!(serving.spawned.stopped(), "");
}

#[test]
fn serve_answers_each_request_from_the_store_as_it_then_stands() {
    let host = Host::stocked();
    let mut serving = host.serve(&[]);
    assert!(!serving.page("/facts").contains("lantern/wick"));
    assert!(
        serving
            .page("/")
            .contains("<span class=\"label\">2 facts</span>")
    );

    host.fact("fact", "lantern/wick");

    let facts = serving.page("/facts");
    assert!(facts.contains(">lantern/wick</a>"), "{facts}");
    let home = serving.page("/");
    assert!(
        home.contains("<span class=\"label\">3 facts</span>"),
        "{home}"
    );
    serving.running();
}

#[test]
fn serve_answers_500_while_the_store_or_the_config_is_gone_and_keeps_serving() {
    let host = Host::stocked();
    let mut serving = host.serve(&[]);
    assert!(serving.page("/").contains(">lantern</a>"));

    let config = host.root.join("next/config.toml");
    for (held, why) in [
        (host.store(), "store is not a directory"),
        (config, "this machine is not set up"),
    ] {
        let away = host.root.join("away");
        fs::rename(&held, &away).unwrap();
        for target in ["/", "/facts", "/nowhere"] {
            let (status, body) = serving.get(target);
            assert_eq!(status, 500, "{target} without {}: {body}", held.display());
            assert!(body.contains("<h1>500</h1>"), "{body}");
            assert!(body.contains(why), "{body}");
            assert!(!body.contains(">lantern</a>"), "{body}");
        }
        serving.running();

        fs::rename(&away, &held).unwrap();
        assert!(serving.page("/").contains(">lantern</a>"));
    }
    serving.running();
    assert_eq!(serving.spawned.stopped(), "");
}

#[test]
fn serve_answers_only_a_request_that_names_it_by_an_address_or_a_host_it_was_given() {
    let host = Host::stocked();
    let mut serving = host.serve(&[]);
    for other in ["evil.example", "desk.local"] {
        let (status, body) = serving.asked(other, "/");
        assert_eq!(status, 421, "{other}: {body}");
        assert!(body.contains("<h1>421</h1>"), "{body}");
        assert!(!body.contains(">lantern</a>"), "{body}");
    }
    assert_eq!(serving.asked("localhost", "/").0, 200);
    serving.running();
    drop(serving);

    let mut named = host.serve(&["--host", "desk.local", "--host", "atlas"]);
    for own in ["desk.local", "atlas:8080"] {
        let (status, body) = named.asked(own, "/");
        assert_eq!(status, 200, "{own}: {body}");
        assert!(body.contains(">lantern</a>"), "{body}");
    }
    assert_eq!(named.asked("evil.example", "/").0, 421);
    named.running();
}

#[test]
fn serve_is_refused_before_it_listens_on_a_host_or_an_address_it_cannot_serve() {
    let bind = ["serve", "--bind", "127.0.0.1:0"];
    let new = Host::new();
    assert_refused(&new.ends(&bind), 1, NOT_SET_UP);

    let host = Host::set_up("desk");
    let away = host.root.join("away");
    fs::rename(host.store(), &away).unwrap();
    assert_refused(
        &host.ends(&bind),
        1,
        &format!(
            "worklog: {}: this machine's store is not a directory; {} names it\n",
            host.store().display(),
            host.root.join("next/config.toml").display()
        ),
    );
    fs::rename(&away, host.store()).unwrap();

    let taken = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let address = taken.local_addr().expect("its address").to_string();
    let busy = host.ends(&["serve", "--bind", &address]);
    assert_eq!((busy.stdout.as_str(), busy.code), ("", Some(1)));
    let named = format!("worklog: {address}: ");
    assert!(busy.stderr.starts_with(&named), "{}", busy.stderr);

    for line in [
        &["serve", "--bind", "desk"][..],
        &["serve", "--bind", "localhost:8080"],
        &["serve", "--bind", "127.0.0.1:0", "--json"],
        &["--json", "serve", "--bind", "127.0.0.1:0"],
    ] {
        let ran = host.ends(line);
        assert_eq!((ran.stdout.as_str(), ran.code), ("", Some(2)), "{line:?}");
        assert!(ran.stderr.starts_with("error: "), "{}", ran.stderr);
    }
}
