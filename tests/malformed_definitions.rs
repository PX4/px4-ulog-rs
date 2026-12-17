//! Definitions that are small on disk but expensive to expand, and messages
//! shorter than their fixed part. Each of these used to panic, overflow the
//! stack, or take gigabytes or minutes; all must now return an error quickly.

mod helpers;

use helpers::ULogBuilder;
use px4_ulog::stream_parser::file_reader::LogParser;
use px4_ulog::stream_parser::model::{DataMessage, UlogParseError};

fn parse_bytes(bytes: &[u8]) -> Result<(), UlogParseError> {
    let mut noop_data = |_: &DataMessage| {};
    let mut parser = LogParser::default();
    parser.set_data_message_callback(&mut noop_data);
    parser.consume_bytes(bytes)
}

fn assert_error_contains(bytes: &[u8], expected: &str) {
    let msg = format!("{:?}", parse_bytes(bytes).unwrap_err());
    assert!(msg.contains(expected), "got: {}", msg);
}

// =============================================================================
// Messages shorter than the fields the parser reads
// =============================================================================

#[test]
fn short_add_logged_message_is_rejected() {
    for payload in [&b""[..], &[0u8][..], &[0u8, 1][..]] {
        let mut builder = ULogBuilder::new();
        builder
            .flag_bits()
            .format("accel", &[("uint64_t", "timestamp")])
            .unknown_message(b'A', payload);
        assert_error_contains(&builder.build(), "AddLoggedMessage too short");
    }
}

#[test]
fn short_parameter_message_is_rejected() {
    let mut builder = ULogBuilder::new();
    builder.flag_bits().unknown_message(b'P', b"");
    assert_error_contains(&builder.build(), "too short");

    // key_len points past the end of the message
    let mut builder = ULogBuilder::new();
    builder.flag_bits().unknown_message(b'P', b"\xffint32_t A");
    assert_error_contains(&builder.build(), "key_len");
}

// =============================================================================
// Array lengths
// =============================================================================

#[test]
fn negative_array_length_is_rejected() {
    let mut builder = ULogBuilder::new();
    builder
        .flag_bits()
        .format("accel", &[("uint64_t", "timestamp"), ("uint8_t[-5]", "x")]);
    assert_error_contains(&builder.build(), "invalid type string");
}

// =============================================================================
// Formats that expand to far more than their size on disk
// =============================================================================

#[test]
fn arrays_of_empty_formats_are_bounded() {
    // An empty format takes no bytes, so the 16-bit offset limit never trips:
    // 32767^3 iterations without the cost limit.
    let mut builder = ULogBuilder::new();
    builder
        .flag_bits()
        .unknown_message(b'F', b"e:")
        .format("b", &[("e[32767]", "y")])
        .format("c", &[("b[32767]", "z")])
        .format("accel", &[("uint64_t", "timestamp"), ("c[32767]", "x")])
        .add_logged(0, 0, "accel");
    assert_error_contains(&builder.build(), "too large");
}

#[test]
fn arrays_of_formats_with_zero_length_fields_are_bounded() {
    // A zero-length array adds no element, but each one is still visited every
    // time the format around it is expanded.
    let fields: Vec<(String, String)> = (0..2000)
        .map(|i| ("uint8_t[0]".to_string(), format!("z{}", i)))
        .collect();
    let fields: Vec<(&str, &str)> = fields
        .iter()
        .map(|(t, n)| (t.as_str(), n.as_str()))
        .collect();
    let mut builder = ULogBuilder::new();
    builder
        .flag_bits()
        .format("z", &fields)
        .format("accel", &[("uint64_t", "timestamp"), ("z[32767]", "x")])
        .add_logged(0, 0, "accel");
    assert_error_contains(&builder.build(), "too large");
}

#[test]
fn many_maximal_formats_are_bounded() {
    // Every format is flattened to one entry per array element, about 10 MB
    // each here, whether or not anything subscribes to it.
    let mut builder = ULogBuilder::new();
    builder.flag_bits();
    for i in 0..400 {
        builder.format(
            &format!("f{}", i),
            &[("uint8_t[32767]", "a"), ("uint8_t[32766]", "b")],
        );
    }
    builder.logged_string(b'6', 0, "start of data");
    assert_error_contains(&builder.build(), "too large");
}

#[test]
fn many_subscriptions_to_a_maximal_format_are_bounded() {
    // Each AddLoggedMessage keeps its own copy of the flattened format.
    let mut builder = ULogBuilder::new();
    builder
        .flag_bits()
        .format("big", &[("uint8_t[32767]", "a"), ("uint8_t[32766]", "b")]);
    for msg_id in 0..512 {
        builder.add_logged(msg_id, 0, "big");
    }
    assert_error_contains(&builder.build(), "too large");
}

#[test]
fn long_field_names_in_arrays_are_bounded() {
    // Every array element carries a copy of the field name.
    let name = "n".repeat(60000);
    let mut builder = ULogBuilder::new();
    builder
        .flag_bits()
        .format("accel", &[("uint8_t[32767]", name.as_str())])
        .add_logged(0, 0, "accel");
    assert_error_contains(&builder.build(), "too large");
}

#[test]
fn deeply_nested_formats_are_rejected() {
    // One recursion level per format: this overflowed the stack.
    let mut builder = ULogBuilder::new();
    builder.flag_bits();
    for i in 0..5000 {
        builder.format(&format!("f{}", i), &[(&format!("f{}", i + 1), "x")]);
    }
    builder
        .format("f5000", &[("uint8_t", "x")])
        .add_logged(0, 0, "f0");
    assert_error_contains(&builder.build(), "nested too deeply");
}

#[test]
fn nesting_just_over_the_limit_is_rejected() {
    let mut builder = ULogBuilder::new();
    builder.flag_bits();
    for i in 0..32 {
        builder.format(&format!("f{}", i), &[(&format!("f{}", i + 1), "x")]);
    }
    builder
        .format("f32", &[("uint8_t", "x")])
        .add_logged(0, 0, "f0");
    assert_error_contains(&builder.build(), "nested too deeply");
}

// =============================================================================
// The limits leave room for anything a real log does
// =============================================================================

#[test]
fn largest_possible_format_still_parses() {
    // 65533 one-byte fields fill a Data message completely.
    let mut builder = ULogBuilder::new();
    builder
        .flag_bits()
        .format("big", &[("uint8_t[32767]", "a"), ("uint8_t[32766]", "b")])
        .add_logged(0, 0, "big")
        .add_logged(1, 1, "big");
    builder.data(0, &vec![7u8; 65533]);

    let mut count = 0;
    let mut callback = |msg: &DataMessage| {
        assert_eq!(msg.flattened_format.fields.len(), 65533);
        count += 1;
    };
    let mut parser = LogParser::default();
    parser.set_data_message_callback(&mut callback);
    parser.consume_bytes(&builder.build()).unwrap();
    assert_eq!(count, 1);
}

#[test]
fn nesting_up_to_the_limit_still_parses() {
    let mut builder = ULogBuilder::new();
    builder.flag_bits();
    for i in 0..31 {
        builder.format(&format!("f{}", i), &[(&format!("f{}", i + 1), "x")]);
    }
    builder
        .format("f31", &[("uint8_t", "x")])
        .add_logged(0, 0, "f0");
    builder.data(0, &[1]);
    parse_bytes(&builder.build()).unwrap();
}

#[test]
fn zero_length_array_still_parses() {
    let mut builder = ULogBuilder::new();
    builder
        .flag_bits()
        .format("accel", &[("uint64_t", "timestamp"), ("uint8_t[0]", "x")])
        .add_logged(0, 0, "accel");
    builder.data(0, &0u64.to_le_bytes());
    parse_bytes(&builder.build()).unwrap();
}
