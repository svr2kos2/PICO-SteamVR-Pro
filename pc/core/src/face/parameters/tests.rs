use super::*;
use serde_json::json;

fn layout() -> Value {
    let group = format!("{ROOT}/v2");
    let mut tree = json!({"FULL_PATH":ROOT,"CONTENTS":{"v2":{"FULL_PATH":group,"CONTENTS":{}}}});
    let params = &mut tree["CONTENTS"]["v2"]["CONTENTS"];
    for (name, ty, access) in [
        ("JawOpen", "f", 3),
        ("EyeLidLeft", "f", 2),
        ("EyeY", "f", 3),
        ("SmileSadRight1", "T", 3),
        ("SmileSadRight2", "F", 3),
        ("SmileSadRight4", "T", 3),
        ("SmileSadRightNegative", "T", 3),
        ("SmileSadRight16", "T", 3),
        ("LipFunnel1", "T", 2),
        ("LipFunnel2", "T", 2),
        ("LipFunnel4", "T", 2),
        ("EyeTrackingActive", "f", 3),
        ("JawXNegative", "T", 3),
        ("EyeLidRight", "f", 1),
        ("SmileSadLeft1", "i", 3),
        ("Menu", "T", 3),
        ("TongueX", "f", 3),
    ] {
        params[name] = json!({"TYPE":ty,"ACCESS":access,"FULL_PATH":format!("{group}/{name}")});
    }
    params["TongueX"]["FULL_PATH"] = json!("/avatar/parameters/Toggle/LipTracking");
    tree
}

#[test]
fn only_bind_writable_recognized_paths_and_contiguous_bits() {
    let mut tree = layout();
    let b = Bindings::discover(&tree).unwrap();
    assert_eq!(b.count(), 10);
    assert!(b.gaze && b.lids);
    tree["CONTENTS"]["v2"]["FULL_PATH"] = json!("/avatar/parameters/v1");
    assert!(Bindings::discover(&tree).is_none());
    let nested = layout()
        .to_string()
        .replace("/parameters/v2", "/parameters/Nested/v2");
    let inner: Value = serde_json::from_str(&nested).unwrap();
    let outer = json!({"FULL_PATH":ROOT,"CONTENTS":{"Nested":{
        "FULL_PATH":"/avatar/parameters/Nested","CONTENTS":inner["CONTENTS"]
    }}});
    assert_eq!(Bindings::discover(&outer).unwrap().count(), 10);
}

#[test]
fn osc_bits_sign_saturation_incremental_refresh_and_neutral() -> io::Result<()> {
    let sink = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let target = sink.local_addr()?.port();
    sink.set_read_timeout(Some(Duration::from_millis(500)))?;
    let bindings = Bindings::discover(&layout()).unwrap();
    let mut state = Updates::default();
    let receive = || -> io::Result<BTreeMap<String, f32>> {
        let mut buf = [0; LIMIT];
        let n = sink.recv(&mut buf)?;
        assert_eq!(&buf[..16], BUNDLE);
        let mut rest = &buf[16..n];
        let mut result = BTreeMap::new();
        while !rest.is_empty() {
            let n = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            let msg = &rest[4..4 + n];
            let end = msg.iter().position(|&b| b == 0).unwrap();
            let name = std::str::from_utf8(&msg[..end])
                .unwrap()
                .strip_prefix("/avatar/parameters/v2/")
                .unwrap();
            let value = match &msg[(end + 1).next_multiple_of(4)..] {
                b",T\0\0" => 1.,
                b",F\0\0" => 0.,
                [b',', b'f', 0, 0, a, b, c, d] => f32::from_be_bytes([*a, *b, *c, *d]),
                _ => panic!("bad OSC encoding"),
            };
            assert!(result.insert(name.to_owned(), value).is_none());
            rest = &rest[4 + n..];
        }
        Ok(result)
    };
    let mut blob = [0; 102];
    blob[36] = 128;
    blob[74] = 160; // -0.627 -> sign and bits 4 + 1
    blob[50..54].fill(255);
    state.send(&udp, target, &bindings, &blob)?;
    let first = receive()?;
    assert_eq!(first.len(), 10);
    assert_eq!(first["JawOpen"], 128. / 255.);
    assert_eq!(first["EyeLidLeft"], 0.75);
    for name in [
        "SmileSadRightNegative",
        "SmileSadRight4",
        "SmileSadRight1",
        "LipFunnel1",
        "LipFunnel2",
        "LipFunnel4",
    ] {
        assert_eq!(first[name], 1., "{name}");
    }
    assert_eq!(first["SmileSadRight2"], 0.);
    state.send(&udp, target, &bindings, &blob)?;
    blob[9] = 255;
    state.send(&udp, target, &bindings, &blob)?;
    assert_eq!(receive()?, BTreeMap::from([("EyeLidLeft".to_string(), 0.)]));
    state.refresh = None;
    state.send(&udp, target, &bindings, &[0; 102])?;
    let last = receive()?;
    assert_eq!(last.len(), 10);
    assert_eq!(last["EyeLidLeft"], 0.75);
    assert_eq!(last["JawOpen"], 0.);
    assert_eq!(last["SmileSadRightNegative"], 0.);
    Ok(())
}
