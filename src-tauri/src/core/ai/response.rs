//! What comes back from the AI, checked (plan D9). Only the ids we sent count; anything else
//! in the reply is data. A field that does not fit makes that folder "모름", never a guess.

use serde_json::Value;

use crate::core::rules::Grade;

/// Below this the grade becomes "모름" (SPEC: confidence < 0.8 → unknown).
pub const MIN_CONFIDENCE: f64 = 0.8;
pub const NAME_CHARS: usize = 80;
pub const TEXT_CHARS: usize = 200;

/// One folder's checked answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub grade: Grade,
    pub name: String,
    pub reason: String,
    pub restore_hint: String,
    pub confidence: f64,
    /// The AI gave this answer (false: a stand-in for a folder the reply left out). Only
    /// answers are cached.
    pub answered: bool,
}

impl Answer {
    /// The AI gave nothing usable for this folder.
    pub fn none(why: &str) -> Answer {
        Answer {
            grade: Grade::Unknown,
            name: String::new(),
            reason: why.to_string(),
            restore_hint: String::new(),
            confidence: 0.0,
            answered: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// The HTTP body is not the Gemini reply shape.
    Envelope,
    /// The model stopped without an answer (safety block, length, …).
    Blocked(String),
    /// The answer text is not the JSON the schema asks for.
    NotJson,
}

/// The answer text of a `generateContent` reply: the text parts of the first candidate,
/// thought parts left out.
pub fn answer_text(body: &str) -> Result<String, ParseError> {
    let v: Value = serde_json::from_str(body).map_err(|_| ParseError::Envelope)?;
    if let Some(r) = v["promptFeedback"]["blockReason"].as_str() {
        return Err(ParseError::Blocked(clean(r, 40)));
    }
    let cand = v["candidates"].get(0).ok_or(ParseError::Envelope)?;
    let parts = cand["content"]["parts"].as_array();
    let text: String = parts
        .into_iter()
        .flatten()
        .filter(|p| p["thought"].as_bool() != Some(true))
        .filter_map(|p| p["text"].as_str())
        .collect();
    if text.trim().is_empty() {
        let why = cand["finishReason"].as_str().unwrap_or("빈 응답");
        return Err(ParseError::Blocked(clean(why, 40)));
    }
    Ok(text)
}

/// Checks the answer text against the ids sent. Every sent id gets an answer, in `sent`'s
/// order: a missing or repeated id is "모름" (SPEC 3: id로만 매칭).
pub fn parse(text: &str, sent: &[String]) -> Result<Vec<(String, Answer)>, ParseError> {
    let v: Value = serde_json::from_str(text.trim()).map_err(|_| ParseError::NotJson)?;
    let results = v["results"].as_array().ok_or(ParseError::NotJson)?;
    let mut found: Vec<Option<Answer>> = vec![None; sent.len()];
    let mut repeated = vec![false; sent.len()];
    for r in results {
        let Some(id) = r["id"].as_str() else { continue };
        let Some(at) = sent.iter().position(|s| s == id) else {
            continue;
        };
        if found[at].is_some() {
            repeated[at] = true;
            continue;
        }
        found[at] = Some(answer(r));
    }
    Ok(sent
        .iter()
        .zip(found)
        .zip(repeated)
        .map(|((id, a), rep)| {
            let a = match (a, rep) {
                (_, true) => Answer::none("AI 응답에 같은 폴더가 두 번 나와 쓰지 않았습니다."),
                (Some(a), false) => a,
                (None, false) => Answer::none("AI 응답에 이 폴더가 없었습니다."),
            };
            (id.clone(), a)
        })
        .collect())
}

fn answer(r: &Value) -> Answer {
    let grade = match r["grade"].as_str() {
        Some("safe") => Grade::Safe,
        Some("likely_safe") => Grade::LikelySafe,
        Some("user_data") => Grade::UserData,
        _ => Grade::Unknown,
    };
    let confidence = r["confidence"]
        .as_f64()
        .filter(|c| c.is_finite())
        .map_or(0.0, |c| c.clamp(0.0, 1.0));
    let name = clean(r["name"].as_str().unwrap_or(""), NAME_CHARS);
    let mut reason = clean(r["reason"].as_str().unwrap_or(""), TEXT_CHARS);
    let restore_hint = clean(r["restore_hint"].as_str().unwrap_or(""), TEXT_CHARS);
    let grade = if confidence < MIN_CONFIDENCE && grade != Grade::Unknown {
        reason = format!("AI도 확실하지 않음: {reason}");
        Grade::Unknown
    } else {
        grade
    };
    Answer {
        grade,
        name,
        reason,
        restore_hint,
        confidence,
        answered: true,
    }
}

/// One line of at most `max` characters: control, direction-override and invisible format
/// characters dropped (they could make the reason line show something other than what it
/// holds), whitespace runs folded to one space.
pub fn clean(s: &str, max: usize) -> String {
    let kept: String = s
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !is_hidden(*c))
        .collect();
    let folded = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = folded.chars().take(max).collect();
    if folded.chars().count() > max {
        out.pop();
        out.push('…');
    }
    out
}

/// Direction controls, and format characters that show nothing (zero-width, word joiner,
/// byte order mark, soft hyphen, tag characters; audit M5 참고 2).
fn is_hidden(c: char) -> bool {
    matches!(c,
        '\u{200B}'..='\u{200F}' | '\u{061C}' | '\u{00AD}' | '\u{180E}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ids(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("f{i}")).collect()
    }

    fn reply(results: Value) -> String {
        json!({ "results": results }).to_string()
    }

    fn one(r: Value) -> Answer {
        parse(&reply(json!([r])), &ids(1)).unwrap().remove(0).1
    }

    #[test]
    fn m5_parse_takes_a_good_answer() {
        let a = one(
            json!({"id":"f1","name":"Gradle 캐시","grade":"safe","reason":"빌드 캐시","restore_hint":"다시 빌드","confidence":0.93}),
        );
        assert_eq!(a.grade, Grade::Safe);
        assert_eq!(a.name, "Gradle 캐시");
        assert_eq!(a.reason, "빌드 캐시");
        assert_eq!(a.restore_hint, "다시 빌드");
        assert!((a.confidence - 0.93).abs() < 1e-9);
    }

    #[test]
    fn m5_parse_hostile_answers() {
        let base = || json!({"id":"f1","name":"n","grade":"safe","reason":"r","restore_hint":"","confidence":0.9});
        let with = |k: &str, v: Value| {
            let mut b = base();
            b[k] = v;
            b
        };
        // Grade outside the four values.
        assert_eq!(one(with("grade", json!("very_safe"))).grade, Grade::Unknown);
        assert_eq!(one(with("grade", json!(1))).grade, Grade::Unknown);
        // Low, missing, out-of-range or non-number confidence.
        let low = one(with("confidence", json!(0.79)));
        assert_eq!(low.grade, Grade::Unknown);
        assert!(low.reason.starts_with("AI도 확실하지 않음"));
        assert_eq!(one(with("confidence", json!("0.99"))).grade, Grade::Unknown);
        assert_eq!(one(with("confidence", json!(7))).confidence, 1.0);
        assert_eq!(one(with("confidence", json!(-1))).grade, Grade::Unknown);
        let mut no_conf = base();
        no_conf.as_object_mut().unwrap().remove("confidence");
        assert_eq!(one(no_conf).grade, Grade::Unknown);
        // Exactly the threshold is enough.
        assert_eq!(one(with("confidence", json!(0.8))).grade, Grade::Safe);
        // Long text is cut, control and direction characters dropped, lines folded.
        let long = one(with("reason", json!("가".repeat(500))));
        assert_eq!(long.reason.chars().count(), TEXT_CHARS);
        assert!(long.reason.ends_with('…'));
        let name = one(with("name", json!("a\u{202E}b\u{0007}c\nd\te")));
        assert_eq!(name.name, "abc d e");
        // Audit M5 참고 2: invisible format characters go too; Korean stays whole.
        let hidden = one(with(
            "name",
            json!("안\u{200B}전\u{2060}\u{FEFF}\u{00AD}\u{E0041}\u{E0042}"),
        ));
        assert_eq!(hidden.name, "안전");
        assert_eq!(
            one(with("name", json!("x".repeat(100))))
                .name
                .chars()
                .count(),
            NAME_CHARS
        );
        // Wrong field types read as empty.
        assert_eq!(one(with("reason", json!({"a":1}))).reason, "");
    }

    #[test]
    fn m5_parse_matches_ids_only() {
        let sent = ids(3);
        let text = reply(json!([
            {"id":"f3","name":"c","grade":"user_data","reason":"r3","restore_hint":"","confidence":0.9},
            {"id":"zz","name":"x","grade":"safe","reason":"x","restore_hint":"","confidence":1},
            {"id":"f1","name":"a","grade":"safe","reason":"r1","restore_hint":"","confidence":0.9},
            {"id":"f1","name":"a2","grade":"safe","reason":"r1b","restore_hint":"","confidence":0.9},
            {"name":"noid","grade":"safe","reason":"","restore_hint":"","confidence":1},
            {"id":2,"name":"numeric id","grade":"safe","reason":"","restore_hint":"","confidence":1}
        ]));
        let out = parse(&text, &sent).unwrap();
        assert_eq!(
            out.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(),
            ["f1", "f2", "f3"]
        );
        // f1 came twice: not used.
        assert_eq!(out[0].1.grade, Grade::Unknown);
        assert!(out[0].1.reason.contains("두 번"));
        // f2 missing.
        assert_eq!(out[1].1.grade, Grade::Unknown);
        assert!(out[1].1.reason.contains("없었습니다"));
        assert_eq!(out[2].1.grade, Grade::UserData);
    }

    #[test]
    fn m5_parse_refuses_what_is_not_the_schema() {
        assert_eq!(parse("not json", &ids(1)), Err(ParseError::NotJson));
        assert_eq!(parse("{\"items\":[]}", &ids(1)), Err(ParseError::NotJson));
        assert_eq!(parse("[1,2]", &ids(1)), Err(ParseError::NotJson));
        // An empty list is a reply: every folder is "모름".
        let out = parse("{\"results\":[]}", &ids(2)).unwrap();
        assert!(out.iter().all(|(_, a)| a.grade == Grade::Unknown));
    }

    #[test]
    fn m5_answer_text_reads_the_first_candidate() {
        let body = json!({"candidates":[{"content":{"parts":[
            {"text":"thinking","thought":true},
            {"text":"{\"results\":"},
            {"text":"[]}"}
        ]},"finishReason":"STOP"}]})
        .to_string();
        assert_eq!(answer_text(&body).unwrap(), "{\"results\":[]}");
        assert_eq!(answer_text("<html>"), Err(ParseError::Envelope));
        assert_eq!(answer_text("{}"), Err(ParseError::Envelope));
        let blocked = json!({"promptFeedback":{"blockReason":"SAFETY"}}).to_string();
        assert_eq!(
            answer_text(&blocked),
            Err(ParseError::Blocked("SAFETY".into()))
        );
        let empty = json!({"candidates":[{"content":{"parts":[]},"finishReason":"MAX_TOKENS"}]})
            .to_string();
        assert_eq!(
            answer_text(&empty),
            Err(ParseError::Blocked("MAX_TOKENS".into()))
        );
    }
}
