#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| expat_xml::fuzz_parse(data));
