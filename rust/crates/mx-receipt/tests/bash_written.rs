//! Receipts that the bash gate wrote, frozen in `tests/golden/bash-written/`.
//!
//! `receipt 7 <head> <proof>` of `bin/maintainer-merge` wrote these five files (asserted receipts, with
//! proofs that differ in what `json.dump` has to escape) under the key in `receipt.key`. The tests read the
//! files and not the bash gate, so a receipt that the old gate wrote keeps verifying after the gate is gone.
//! They replace direction (a) of `interop.sh` and its controls (c) on the Rust side.
//!
//! The pull request numbers and proofs are those of `interop.sh`: 7 (ASCII), 8 (accents and a euro sign), 9
//! (characters beyond the BMP), 10 (quotes, backslash, tab, newline, control bytes), 12345 (a long proof, a
//! seven-character head).
mod common;
use mx_receipt::{Key, ReceiptError, Stored, pyjson};
use serde_json::Value;

const PRS: [&str; 5] = ["7", "8", "9", "10", "12345"];

fn dir() -> String {
    format!("{}/tests/golden/bash-written", env!("CARGO_MANIFEST_DIR"))
}

fn read(name: &str) -> Vec<u8> {
    let path = format!("{}/{name}", dir());
    std::fs::read(&path)
        .unwrap_or_else(|error| panic!("cannot read the golden file {path}: {error}"))
}

fn key() -> Key {
    Key::from_file_bytes(&read("receipt.key")).unwrap()
}

fn receipt(pr: &str) -> Vec<u8> {
    read(&format!("asserted-{pr}.json"))
}

fn check(
    bytes: &[u8],
    pr: &str,
    unattended: bool,
) -> Result<mx_receipt::Receipt<mx_receipt::Signed>, ReceiptError> {
    Stored::parse(bytes)?.check(&key(), pr, unattended)
}

#[test]
fn every_receipt_the_bash_gate_wrote_verifies_and_writes_back_to_the_same_bytes() {
    let mut ran = 0;
    for pr in PRS {
        let bytes = receipt(pr);
        let verified = check(&bytes, pr, false).unwrap_or_else(|error| panic!("#{pr}: {error}"));
        assert_eq!(verified.to_bytes(), bytes, "#{pr} did not write back to the bytes bash wrote");
        ran += 1;
    }
    assert_eq!(ran, 5);
}

#[test]
fn an_unattended_run_refuses_every_receipt_the_bash_gate_wrote_because_it_is_asserted() {
    for pr in PRS {
        let error = check(&receipt(pr), pr, true).err();
        assert_eq!(
            error,
            Some(ReceiptError::KindNotSpendable { kind: "asserted".into() }),
            "#{pr}"
        );
        assert!(error.unwrap().to_string().contains("not 'observed'"));
    }
}

#[test]
fn an_edited_receipt_is_refused_with_the_signature_message() {
    let text = String::from_utf8(receipt("7")).unwrap();
    let edited = text.replace("plain ascii proof", "plain ascii PROOF");
    assert_ne!(edited, text, "the edit changed nothing, so the control proves nothing");
    let error = check(edited.as_bytes(), "7", false).err();
    assert_eq!(error, Some(ReceiptError::SignatureMismatch));
    assert!(error.unwrap().to_string().contains("does not match its signature"));
}

#[test]
fn a_receipt_whose_keys_were_reordered_is_refused() {
    let Value::Object(mut map) = serde_json::from_slice::<Value>(&receipt("7")).unwrap() else {
        panic!("not an object")
    };
    let kind = map.shift_remove("kind").unwrap();
    let mut reordered = serde_json::Map::new();
    reordered.insert("kind".into(), kind);
    reordered.extend(map);
    let bytes = pyjson::dumps(&Value::Object(reordered)).into_bytes();
    assert_ne!(bytes, receipt("7"));
    assert_eq!(check(&bytes, "7", false).err(), Some(ReceiptError::SignatureMismatch));
}

#[test]
fn a_receipt_with_no_signature_is_refused_as_unsigned() {
    let Value::Object(mut map) = serde_json::from_slice::<Value>(&receipt("7")).unwrap() else {
        panic!("not an object")
    };
    assert!(map.shift_remove("signature").is_some());
    let bytes = pyjson::dumps(&Value::Object(map)).into_bytes();
    let error = check(&bytes, "7", false).err();
    assert_eq!(error, Some(ReceiptError::Unsigned));
    assert!(error.unwrap().to_string().contains("carries no signature"));
}

#[test]
fn a_valid_receipt_copied_to_another_pull_request_names_the_one_it_was_earned_for() {
    let error = check(&receipt("7"), "8", false).err();
    assert_eq!(
        error,
        Some(ReceiptError::WrongPullRequest { wanted: "8".into(), found: "7".into() })
    );
    assert!(error.unwrap().to_string().contains("earned for #7, not #8"));
}

#[test]
fn a_receipt_signed_with_another_key_is_refused() {
    let other = Key::from_file_bytes(b"a different key\n").unwrap();
    let error = Stored::parse(&receipt("7")).unwrap().check(&other, "7", false).err();
    assert_eq!(error, Some(ReceiptError::SignatureMismatch));
}
