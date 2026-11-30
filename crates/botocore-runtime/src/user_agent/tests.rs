use super::*;

#[cfg(unix)]
mod files;

#[cfg(unix)]
#[test]
fn native_uname_supplies_nonempty_host_facts() {
    let host = host();
    assert!(!host.system.is_empty());
    assert!(!host.release.is_empty());
    assert!(!host.machine.is_empty());
}
#[test]
fn os_release_parsing_normalizes_distribution_and_major_version() {
    for (text, id, version) in [
        ("ID=arch\n", "arch", ""),
        ("ID=ol\nVERSION_ID=9.4\n", "oracle", "9"),
        ("ID=opensuse-leap\nVERSION_ID=15.6\n", "opensuse", "15"),
        (
            " id='My Linux' # ignored\nversion_id=123.4 # ignored\n",
            "my_linux",
            "123",
        ),
        (
            "#ID=bad\nID=ubuntu\nVERSION_ID=\"24.04 LTS\"\n",
            "ubuntu",
            "24",
        ),
        ("NAME=x\nVERSION_ID=\"22.04\"\nID=ubuntu\n", "ubuntu", "22"),
        (
            "NAME=\"Arch Linux\"\nID=arch\nBUILD_ID=rolling\n",
            "arch",
            "",
        ),
        ("ID=\"ol\"\nVERSION_ID=\"9.4\"\n", "oracle", "9"),
        ("ID='opensuse-leap'\nVERSION_ID=15.6", "opensuse", "15"),
        ("ID=\"Ubuntu Core\"\r\nVERSION_ID=x1\r\n", "ubuntu_core", ""),
        (
            "# ID=wrong\n  ID=debian # trailing\nid=later\n",
            "later",
            "",
        ),
        ("VERSION_ID=v12\nID=fedora\nVERSION_ID=40\n", "fedora", "40"),
        ("ID=debian#x\n", "debian", ""),
        ("", "", ""),
    ] {
        let distro = parse_os_release(text, OsReleaseExtent::Whole);
        assert_eq!(distro.id, id, "{text:?}");
        assert_eq!(distro.version_major, version, "{text:?}");
    }
}
#[test]
fn os_release_tokenizes_as_distros_shlex_does() {
    for (text, id, version) in [
        ("ID=\"x\r\n", "unknown", ""),
        ("ID=\"x\n", "unknown", ""),
        ("ID='x\n", "unknown", ""),
        ("ID=\"x\r\nVERSION_ID=\"7\"\r\n", "unknown", ""),
        ("ID=\"x\"\r\nVERSION_ID=\"7\"\r\n", "x", "7"),
        ("ID=x\\", "unknown", ""),
        ("ID=\"x\\", "unknown", ""),
        ("ID=\"multi\nline\"\nVERSION_ID=8\n", "multi\nline", "8"),
        ("ID=fe\"do\"ra\n", "fedora", ""),
        ("\"ID=quoted\"\n", "quoted", ""),
        ("ID=\"a\\\"b\\\\c\\d\"\n", "a\"b\\c\\d", ""),
        ("ID='a\\b'\n", "a\\b", ""),
        ("ID=a\\ b\n", "a_b", ""),
        ("# note\rID=centos\rVERSION_ID=7\r", "centos", "7"),
        ("ID=one ID=two\n", "two", ""),
        ("NAME='it''s'\nID=x=y\n", "x=y", ""),
        ("PRETTY_NAME=\"x # y\"\nID=arch # c\n", "arch", ""),
        ("ID=\n", "", ""),
        ("ID=\u{212A}\n", "k", ""),
        ("ID=x\nVERSION_ID=\"7\n", "unknown", ""),
        ("ID=\"a\r\nb\"\nVERSION_ID=9\n", "a\nb", "9"),
        ("ID=x\rVERSION_ID=8\r", "x", "8"),
        ("NAME=\"a\nID=wrong\"\nID=right\n", "right", ""),
        ("# \"open\nID=x\n", "x", ""),
        ("ID=ub\"untu\"\nVERSION_ID=2\"2.04\"\n", "ubuntu", "22"),
        ("ID=o\"l\"\n", "oracle", ""),
        ("ID=\"x\\\"y\\\\z\\w\"\n", "x\"y\\z\\w", ""),
        ("ID='x\\y'\n", "x\\y", ""),
        ("ID=x\\ y\\\nz\n", "x_y\nz", ""),
        ("ID=\"a#b\"\n", "a#b", ""),
        ("ID=\u{212A}\nVERSION_ID=1\n", "k", "1"),
        ("ID=\u{130}x\n", "i\u{307}x", ""),
    ] {
        let distro = parse_os_release(text, OsReleaseExtent::Whole);
        assert_eq!(distro.id, id, "{text:?}");
        assert_eq!(distro.version_major, version, "{text:?}");
    }
}
#[test]
fn feature_codes_are_unique_alphanumeric_tokens_in_table_order() {
    let codes: Vec<&str> = Feature::ALL.into_iter().map(Feature::code).collect();
    assert_eq!(
        codes.join(","),
        "B,C,E,F,G,M,N,P,Q,T,W,Z,a,b,c,g,v,w,n,z,0,AN,AO,AP,AQ,AR,AS,AT,AU,AV,AW,Ae,Ag"
    );
    for (index, code) in codes.iter().enumerate() {
        assert!(!code.is_empty());
        assert!(
            code.bytes().all(|byte| byte.is_ascii_alphanumeric()),
            "{code}"
        );
        assert!(!codes[index + 1..].contains(code), "{code} repeats");
    }
    let all: Features = Feature::ALL.into_iter().collect();
    assert!(all.iter().eq(Feature::ALL));
    assert!(format!("m/{}", codes.join(",")).len() <= 1024);
}
#[test]
fn sanitizer_replaces_each_disallowed_code_point_with_one_dash() {
    for (text, allow_hash, expected) in [
        (&b"a b#c/\xc3\xa9"[..], false, "a-b-c--"),
        (b"x y#z/\xc3\xa9,ok", true, "x-y#z--,ok"),
        (b"a\xffb\xe2\x82c\xc0\x80d", false, "a-b--c--d"),
        (b"\xed\xa0\x80x", true, "---x"),
        (b"\xf0\x9f\x98\x80x", true, "-x"),
        (b"\xf4\x90\x80\x80x", true, "----x"),
        (b"tab\there\x00\x7f", true, "tab-here--"),
        (b"!$%&'*+-.^_`|~,09AZaz", false, "!$%&'*+-.^_`|~,09AZaz"),
        (b"\"():;<=>?@[\\]{}", true, "---------------"),
        (b"\xc3\xa9", true, "-"),
        (b"\xc3", true, "-"),
        (b"", true, ""),
        (b"a#b", false, "a-b"),
        (b"a#b", true, "a#b"),
    ] {
        assert_eq!(sanitize_bytes(text, allow_hash), expected, "{text:?}");
        if let Ok(text) = std::str::from_utf8(text) {
            assert_eq!(sanitize(text, allow_hash), expected);
        }
    }
}
