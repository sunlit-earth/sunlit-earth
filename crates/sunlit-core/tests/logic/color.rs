use serde::{Deserialize, Serialize};
use sunlit_core::color::Rgb8;

#[test]
fn hex_round_trips_every_channel_value() {
    for value in 0..=u8::MAX {
        for color in [
            Rgb8::new(value, 0, 0),
            Rgb8::new(0, value, 0),
            Rgb8::new(0, 0, value),
            Rgb8::new(value, value.wrapping_mul(7), value.wrapping_add(128)),
        ] {
            assert_eq!(Rgb8::parse_hex(&color.to_hex()), Some(color), "{color:?}");
        }
    }
}

#[test]
fn hex_is_written_in_lower_case_with_a_hash() {
    assert_eq!(Rgb8::new(10, 30, 60).to_hex(), "#0a1e3c");
    assert_eq!(Rgb8::new(255, 171, 0).to_string(), "#ffab00");
}

#[test]
fn hex_reads_with_or_without_the_hash_in_either_case() {
    let expected = Some(Rgb8::new(0xab, 0xcd, 0xef));
    for text in [
        "#abcdef",
        "abcdef",
        "#ABCDEF",
        "ABCDEF",
        "#AbCdEf",
        "  #abcdef\n",
    ] {
        assert_eq!(Rgb8::parse_hex(text), expected, "{text:?}");
    }
}

#[test]
fn hex_rejects_other_lengths_and_non_hex_digits() {
    for text in [
        "", "#", "#abc", "abc", "#abcde", "#abcdef0", "##abcdef", "#abcdeg", "#+abcde", "#-1bcde",
        "#ab cde", "0xabcd", "#éabcd",
    ] {
        assert_eq!(Rgb8::parse_hex(text), None, "{text:?}");
    }
}

#[test]
fn serde_writes_and_reads_the_hex_text() {
    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Holder {
        color: Rgb8,
    }
    let holder = Holder {
        color: Rgb8::new(5, 5, 15),
    };
    let text = toml::to_string(&holder).expect("serialize");
    assert_eq!(text.trim(), "color = \"#05050f\"");
    assert_eq!(
        toml::from_str::<Holder>(&text).expect("deserialize"),
        holder
    );
    assert!(toml::from_str::<Holder>("color = \"#05050\"").is_err());
    assert!(toml::from_str::<Holder>("color = 5").is_err());
}
