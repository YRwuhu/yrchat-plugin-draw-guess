//! Draw-and-guess game logic for the YRChat WASM plugin runtime.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use yrchat_plugin_sdk::{
    export_plugin, AiChatRequest, AiVisionRequest, CharacterEmotionRequest, Plugin,
    PluginHostResult, PluginResponse,
};

#[derive(Default)]
struct DrawGuessPlugin {
    answer: Option<String>,
    last_result: Option<RoundResult>,
}

/// Context retained after the main chain finishes, consumed by the async
/// character-comment bypass.
#[derive(Clone)]
struct RoundResult {
    answer: String,
    guess: String,
    abstract_level: String,
    result: String,
}

#[derive(Deserialize, Serialize)]
enum Continuation {
    Topic,
    Vision {
        answer: String,
    },
    Verdict {
        answer: String,
        guess: String,
        abstract_level: String,
    },
    Comment {
        answer: String,
        guess: String,
        abstract_level: String,
        result: String,
    },
    TachieEmotion {
        answer: String,
        guess: String,
        abstract_level: String,
        result: String,
        comment: String,
    },
}

#[derive(Deserialize)]
struct VisionGuess {
    #[serde(default)]
    guess: String,
    #[serde(default = "default_confidence")]
    confidence: String,
    #[serde(default = "default_abstract_level")]
    abstract_level: String,
}

fn default_confidence() -> String {
    "low".to_string()
}
fn default_abstract_level() -> String {
    "抽象".to_string()
}

fn normalize_topic(value: &str) -> String {
    let first_line = value.lines().next().unwrap_or_default().trim();
    let without_label = ["题目是", "答案是", "题目", "答案"]
        .iter()
        .find_map(|prefix| first_line.strip_prefix(prefix))
        .unwrap_or(first_line);
    without_label
        .trim_start_matches(['：', ':'])
        .trim_matches(['"', '\'', '“', '”', '《', '》', '。', '.', '！', '!'])
        .trim()
        .chars()
        .take(16)
        .collect()
}

fn parse_match(value: &Value) -> bool {
    let compact: String = value
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|ch| !ch.is_whitespace() && !is_answer_punctuation(*ch))
        .map(fold_fullwidth_ascii)
        .collect::<String>()
        .to_lowercase();
    if compact.is_empty() {
        return false;
    }
    // Reject explicit negatives before the affirmative prefix matching below,
    // so answers like "不是", "不对", "算了" or "是不像" never count as a match.
    if compact.starts_with("不是")
        || compact.starts_with("是不")
        || compact.starts_with("不对")
        || compact.starts_with("对不")
        || compact.starts_with("否")
        || compact.starts_with("算了")
    {
        return false;
    }
    matches!(
        compact.as_str(),
        "true" | "yes" | "y" | "ture" | "t" | "yeah" | "yep" | "correct" | "right"
            | "√" | "✓" | "✔"
    ) || compact.starts_with("是")
        || compact.starts_with("对")
        || compact.starts_with("没错")
        || compact.starts_with("算")
}

/// Maps full-width ASCII letters (e.g. ＴＲＵＥ) to their ASCII form.
fn fold_fullwidth_ascii(ch: char) -> char {
    if ('Ａ'..='Ｚ').contains(&ch) {
        char::from_u32(ch as u32 - 0xfee0).unwrap_or(ch)
    } else if ('ａ'..='ｚ').contains(&ch) {
        char::from_u32(ch as u32 - 0xfee0).unwrap_or(ch)
    } else {
        ch
    }
}

/// Punctuation and quote characters stripped when normalizing answers, so
/// "是的。" and `苹果` both fold to their bare word form.
fn is_answer_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '。' | '，' | ',' | '！' | '!' | '？' | '?' | '；' | ';' | '、' | '…' | '·' | '.'
            | '`' | '"' | '\'' | '“' | '”' | '‘' | '’' | '(' | ')' | '（' | '）' | '-' | '_'
    )
}

/// Folds a word for comparison: drops whitespace and punctuation and maps
/// full-width ASCII to its half-width form.
fn fold_answer(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_whitespace() && !is_answer_punctuation(*ch))
        .map(fold_fullwidth_ascii)
        .collect::<String>()
        .to_lowercase()
}

fn ai_chat(
    system: String,
    user: String,
    use_character: bool,
    continuation: Continuation,
) -> PluginResponse<Continuation> {
    PluginResponse::ai_chat(
        AiChatRequest {
            system,
            user,
            use_character,
        },
        continuation,
    )
}

fn comment_effect(
    answer: String,
    guess: String,
    abstract_level: String,
    result: String,
) -> PluginResponse<Continuation> {
    let result_zh = match result.as_str() {
        "correct" => "对",
        "wrong" => "错",
        _ => "没看懂",
    };
    ai_chat(
        "你正在以当前角色本人的人格、口癖和说话风格参加你画我猜。严格遵循宿主提供的角色设定，但本次只输出两段内容，格式必须为：心情|中文。心情必须选择宿主提供的立绘表情名之一；中文是一句自然、简短的角色评论。不要输出日语，不要解释规则，不要使用通用旁白或系统口吻，也不要添加 JSON、Markdown 或其他内容。".to_string(),
        format!("你猜这幅画是‘{guess}’（{abstract_level}）。答案是‘{answer}’，你猜{result_zh}了。请以角色本人语气评价。"),
        true,
        Continuation::Comment { answer, guess, abstract_level, result },
    )
}

fn parse_vision(value: &Value) -> Result<VisionGuess, String> {
    let raw = value.as_str().unwrap_or_default().trim();
    let without_prefix = raw
        .strip_prefix("```json")
        .or_else(|| raw.strip_prefix("```"))
        .or_else(|| raw.strip_prefix("json"))
        .unwrap_or(raw);
    let clean = without_prefix
        .strip_suffix("```")
        .unwrap_or(without_prefix)
        .trim();
    serde_json::from_str(clean)
        .map_err(|error| format!("无法解析视觉模型输出：{error}，原始内容：{raw}"))
}

fn parse_character_reaction(value: &str) -> (String, String) {
    let cleaned = value.trim().trim_matches('`').replace(['\r', '\n'], "");
    let (emotion, comment) = parse_reaction_parts(&cleaned);
    let emotion = emotion.trim().trim_matches(['"', '\'', '“', '”']);
    let comment = comment.trim().trim_matches(['"', '“', '”']);
    (
        if emotion.is_empty() || emotion.chars().count() > 24 {
            "正常".to_string()
        } else {
            emotion.to_string()
        },
        comment.chars().take(60).collect(),
    )
}

fn parse_reaction_parts(cleaned: &str) -> (String, String) {
    // Some models wrap the reaction in a JSON object.
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(cleaned) {
        let emotion = map.get("emotion").and_then(Value::as_str).unwrap_or("正常");
        let comment = map.get("comment").and_then(Value::as_str).unwrap_or_default();
        return (emotion.to_string(), comment.to_string());
    }
    let mut parts = cleaned.split('|');
    let Some(emotion) = parts.next() else {
        return ("正常".to_string(), cleaned.chars().take(60).collect());
    };
    let Some(comment) = parts.next() else {
        return ("正常".to_string(), cleaned.chars().take(60).collect());
    };
    (emotion.trim().to_string(), comment.trim().to_string())
}

fn complete_result(
    answer: String,
    guess: String,
    abstract_level: String,
    result: String,
    comment: String,
) -> PluginResponse<Continuation> {
    PluginResponse::complete(json!({
        "guess": guess,
        "answer": answer,
        "result": result,
        "comment": comment,
        "abstract_level": abstract_level
    }))
}

/// Upper bounds for submitted drawings (base64 text and decoded bytes).
const MAX_IMAGE_B64_LEN: usize = 2 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;

fn decode_image(payload: &Value) -> Result<Vec<u8>, String> {
    let encoded = payload
        .get("imageB64")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let encoded = encoded.split_once(',').map_or(encoded, |(_, data)| data);
    if encoded.is_empty() {
        return Err("绘画内容为空".to_string());
    }
    if encoded.len() > MAX_IMAGE_B64_LEN {
        return Err("绘画图片过大".to_string());
    }
    let decoded = STANDARD
        .decode(encoded)
        .map_err(|error| format!("无法读取绘画图片：{error}"))?;
    if decoded.len() > MAX_IMAGE_BYTES {
        return Err("绘画图片过大".to_string());
    }
    Ok(decoded)
}

impl Plugin for DrawGuessPlugin {
    type Continuation = Continuation;

    fn handle(&mut self, operation: &str, payload: Value) -> PluginResponse<Continuation> {
        match operation {
            "start_round" => {
                self.answer = None;
                ai_chat(
                    "只输出一个中文名词，用于你画我猜游戏，不要任何解释。名词应该是常见物品，如苹果、飞机、猫等。".to_string(),
                    "出题".to_string(),
                    false,
                    Continuation::Topic,
                )
            }
            "submit_drawing" => {
                let Some(answer) = self.answer.clone() else {
                    return PluginResponse::error("当前没有进行中的题目");
                };
                let image = match decode_image(&payload) {
                    Ok(image) => image,
                    Err(error) => return PluginResponse::error(error),
                };
                PluginResponse::ai_vision(
                    AiVisionRequest {
                        system: "这是用户在你画我猜游戏中的手绘作品。猜画的是什么，并评价抽象程度。只返回 JSON：{\"guess\":\"物品名\",\"confidence\":\"high或low\",\"abstract_level\":\"简单/中等/抽象\"}。".to_string(),
                        user: "这是什么？".to_string(),
                        image,
                    },
                    Continuation::Vision { answer },
                )
            }
            "comment" => {
                let Some(context) = self.last_result.clone() else {
                    return PluginResponse::error("当前没有可评论的回合");
                };
                comment_effect(
                    context.answer,
                    context.guess,
                    context.abstract_level,
                    context.result,
                )
            }
            "reset_round" => {
                self.answer = None;
                self.last_result = None;
                PluginResponse::complete(Value::Null)
            }
            "context" => PluginResponse::complete(
                self.answer
                    .as_ref()
                    .map(|answer| {
                        Value::String(format!(
                            "[正在进行你画我猜游戏，题目是‘{answer}’。用户正在绘画或已经提交]"
                        ))
                    })
                    .unwrap_or(Value::Null),
            ),
            _ => PluginResponse::error(format!("未知的插件操作：{operation}")),
        }
    }

    fn resume(
        &mut self,
        continuation: Continuation,
        result: PluginHostResult,
    ) -> PluginResponse<Continuation> {
        if !result.ok {
            // Drop the pending answer so a failed round can be restarted cleanly.
            self.answer = None;
            return PluginResponse::error(if result.error.is_empty() {
                "宿主服务调用失败".to_string()
            } else {
                result.error
            });
        }
        match continuation {
            Continuation::Topic => {
                let answer = normalize_topic(result.value.as_str().unwrap_or_default().trim());
                if answer.is_empty() {
                    return PluginResponse::error("未获取到题目");
                }
                self.answer = Some(answer.clone());
                PluginResponse::complete(Value::String(answer))
            }
            Continuation::Vision { answer } => {
                let vision = match parse_vision(&result.value) {
                    Ok(vision) => vision,
                    Err(error) => return PluginResponse::error(error),
                };
                // The vision model already named the exact answer, so skip the
                // second verification chat and judge it correct right away —
                // regardless of the model's confidence. Without this, a
                // strict-format slip in the verdict reply (e.g. "是的。") could
                // wrongly fail an otherwise exact guess.
                if !fold_answer(&answer).is_empty()
                    && fold_answer(&vision.guess) == fold_answer(&answer)
                {
                    self.answer = None;
                    self.last_result = Some(RoundResult {
                        answer: answer.clone(),
                        guess: vision.guess.clone(),
                        abstract_level: vision.abstract_level.clone(),
                        result: "correct".to_string(),
                    });
                    return complete_result(
                        answer,
                        vision.guess,
                        vision.abstract_level,
                        "correct".to_string(),
                        String::new(),
                    );
                }
                if vision.confidence.eq_ignore_ascii_case("low") || vision.guess.is_empty() {
                    // Nothing to judge: end the round here without a comment.
                    self.answer = None;
                    self.last_result = None;
                    return complete_result(
                        answer,
                        vision.guess,
                        vision.abstract_level,
                        "unknown".to_string(),
                        String::new(),
                    );
                }
                ai_chat(
                    "只回答 true 或 false。这两个词是否是同类物品或近义词？".to_string(),
                    format!("‘{}’和‘{}’", vision.guess, answer),
                    false,
                    Continuation::Verdict {
                        answer,
                        guess: vision.guess,
                        abstract_level: vision.abstract_level,
                    },
                )
            }
            Continuation::Verdict {
                answer,
                guess,
                abstract_level,
            } => {
                let result_text = if parse_match(&result.value) {
                    "correct"
                } else {
                    "wrong"
                };
                self.answer = None;
                self.last_result = Some(RoundResult {
                    answer: answer.clone(),
                    guess: guess.clone(),
                    abstract_level: abstract_level.clone(),
                    result: result_text.to_string(),
                });
                complete_result(answer, guess, abstract_level, result_text.to_string(), String::new())
            }
            Continuation::Comment {
                answer,
                guess,
                abstract_level,
                result: result_text,
            } => {
                let (emotion, comment) =
                    parse_character_reaction(result.value.as_str().unwrap_or_default());
                self.answer = None;
                self.last_result = None;
                PluginResponse::character_emotion(
                    CharacterEmotionRequest { emotion },
                    Continuation::TachieEmotion {
                        answer,
                        guess,
                        abstract_level,
                        result: result_text,
                        comment,
                    },
                )
            }
            Continuation::TachieEmotion {
                answer,
                guess,
                abstract_level,
                result,
                comment,
            } => complete_result(answer, guess, abstract_level, result, comment),
        }
    }
}

export_plugin!(DrawGuessPlugin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_updates_and_clears_context() {
        let mut plugin = DrawGuessPlugin::default();
        assert!(matches!(
            plugin.handle("start_round", json!({})),
            PluginResponse::Effect { .. }
        ));
        let topic = plugin.resume(
            Continuation::Topic,
            PluginHostResult {
                ok: true,
                value: Value::String("苹果".to_string()),
                error: String::new(),
            },
        );
        assert!(matches!(topic, PluginResponse::Complete(value) if value == "苹果"));
        assert!(
            matches!(plugin.handle("context", json!({})), PluginResponse::Complete(value) if value.as_str().is_some_and(|text| text.contains("苹果")))
        );
        assert!(
            matches!(plugin.handle("reset_round", json!({})), PluginResponse::Complete(value) if value.is_null())
        );
    }

    #[test]
    fn normalizes_topics_and_requires_exact_match_response() {
        assert_eq!(normalize_topic("题目是：\"苹果\"。\n不要解释"), "苹果");
        assert!(parse_match(&Value::String(" TRUE ".to_string())));
        assert!(!parse_match(&Value::String("not true".to_string())));
    }

    #[test]
    fn tolerates_llm_output_variants() {
        assert!(parse_match(&Value::String("是".to_string())));
        assert!(parse_match(&Value::String("ＴＲＵＥ".to_string())));
        assert!(parse_match(&Value::String("yes".to_string())));
        assert!(!parse_match(&Value::String("不确定".to_string())));
        assert!(parse_match(&Value::String("是的。".to_string())));
        assert!(parse_match(&Value::String("是！".to_string())));
        assert!(parse_match(&Value::String("对的".to_string())));
        assert!(parse_match(&Value::String("没错".to_string())));
        assert!(parse_match(&Value::String("true.".to_string())));
        assert!(!parse_match(&Value::String("不对".to_string())));
        assert!(!parse_match(&Value::String("不是".to_string())));
        assert!(!parse_match(&Value::String("算了".to_string())));
        assert!(!parse_match(&Value::String("对不对".to_string())));
        assert!(!parse_match(&Value::String("是不像".to_string())));
        assert!(!parse_match(&Value::String("对不上".to_string())));
        assert_eq!(fold_answer("苹果。"), fold_answer("苹果"));
        assert_eq!(fold_answer("ＴＶ"), fold_answer("tv"));
        assert!(parse_vision(&Value::String(
            "```json\n{\"guess\":\"猫\",\"confidence\":\"high\"}\n```".to_string()
        ))
        .is_ok());
        assert!(parse_vision(&Value::String("不是 JSON".to_string())).is_err());
    }

    #[test]
    fn decodes_canvas_data_url() {
        assert_eq!(
            decode_image(&json!({ "imageB64": "data:image/png;base64,AQID" })).unwrap(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn character_reactions_use_emotion_and_chinese_only() {
        assert_eq!(
            parse_character_reaction("开心|画得很像嘛！"),
            ("开心".to_string(), "画得很像嘛！".to_string())
        );
        assert_eq!(
            parse_character_reaction("没有分隔符"),
            ("正常".to_string(), "没有分隔符".to_string())
        );
        assert_eq!(
            parse_character_reaction("害羞|才没有画得很好。|余計な第三段"),
            ("害羞".to_string(), "才没有画得很好。".to_string())
        );
    }

    #[test]
    fn verdict_ends_the_main_chain_and_comment_runs_as_a_bypass() {
        let mut plugin = DrawGuessPlugin::default();
        plugin.resume(
            Continuation::Topic,
            PluginHostResult {
                ok: true,
                value: Value::String("苹果".to_string()),
                error: String::new(),
            },
        );
        assert!(matches!(
            plugin.handle(
                "submit_drawing",
                json!({ "imageB64": "data:image/png;base64,AQID" })
            ),
            PluginResponse::Effect { .. }
        ));
        let verdict = plugin.resume(
            Continuation::Vision {
                answer: "苹果".to_string(),
            },
            PluginHostResult {
                ok: true,
                value: Value::String(
                    "{\"guess\":\"红苹果\",\"confidence\":\"high\",\"abstract_level\":\"简单\"}"
                        .to_string(),
                ),
                error: String::new(),
            },
        );
        let PluginResponse::Effect { continuation, .. } = verdict else {
            panic!("vision should start the verdict chat");
        };
        let completed = plugin.resume(
            continuation,
            PluginHostResult {
                ok: true,
                value: Value::String("true".to_string()),
                error: String::new(),
            },
        );
        let PluginResponse::Complete(value) = completed else {
            panic!("verdict should complete the main chain");
        };
        assert_eq!(value["result"], "correct");
        assert_eq!(value["comment"], "");
        assert!(plugin.last_result.is_some(), "comment context must be retained");

        // The async comment bypass consumes the retained context.
        let PluginResponse::Effect { continuation, .. } = plugin.handle("comment", json!({})) else {
            panic!("comment should start a chat");
        };
        let PluginResponse::Effect { continuation, .. } = plugin.resume(
            continuation,
            PluginHostResult {
                ok: true,
                value: Value::String("开心|我一眼就看出来了！".to_string()),
                error: String::new(),
            },
        ) else {
            panic!("comment should request an emotion change");
        };
        let final_result = plugin.resume(
            continuation,
            PluginHostResult {
                ok: true,
                value: Value::Null,
                error: String::new(),
            },
        );
        assert!(matches!(
            final_result,
            PluginResponse::Complete(value)
                if value["comment"] == "我一眼就看出来了！"
                    && value["result"] == "correct"
        ));
        assert!(plugin.last_result.is_none(), "comment context must be consumed");
    }

    #[test]
    fn exact_vision_guess_completes_as_correct_without_verdict_chat() {
        let mut plugin = DrawGuessPlugin::default();
        plugin.resume(
            Continuation::Topic,
            PluginHostResult {
                ok: true,
                value: Value::String("苹果".to_string()),
                error: String::new(),
            },
        );
        // The vision model names the exact answer (with trailing punctuation);
        // the round must complete as correct without a second verification chat.
        let completed = plugin.resume(
            Continuation::Vision {
                answer: "苹果".to_string(),
            },
            PluginHostResult {
                ok: true,
                value: Value::String(
                    "{\"guess\":\"苹果。\",\"confidence\":\"high\",\"abstract_level\":\"简单\"}"
                        .to_string(),
                ),
                error: String::new(),
            },
        );
        let PluginResponse::Complete(value) = completed else {
            panic!("exact guess should complete without a verdict chat");
        };
        assert_eq!(value["result"], "correct");
        assert!(plugin.last_result.is_some(), "comment context must be retained");

        // An exact guess is still correct when the model marked it low-confidence.
        plugin.resume(
            Continuation::Topic,
            PluginHostResult {
                ok: true,
                value: Value::String("月亮".to_string()),
                error: String::new(),
            },
        );
        let completed = plugin.resume(
            Continuation::Vision {
                answer: "月亮".to_string(),
            },
            PluginHostResult {
                ok: true,
                value: Value::String(
                    "{\"guess\":\"月亮\",\"confidence\":\"low\",\"abstract_level\":\"简单\"}"
                        .to_string(),
                ),
                error: String::new(),
            },
        );
        let PluginResponse::Complete(value) = completed else {
            panic!("exact low-confidence guess should still complete as correct");
        };
        assert_eq!(value["result"], "correct");
    }

    #[test]
    fn character_reaction_changes_tachie_before_returning_game_comment() {
        let mut plugin = DrawGuessPlugin::default();
        let response = plugin.resume(
            Continuation::Comment {
                answer: "苹果".to_string(),
                guess: "苹果".to_string(),
                abstract_level: "简单".to_string(),
                result: "正确".to_string(),
            },
            PluginHostResult {
                ok: true,
                value: Value::String("开心|一眼就被我看出来啦！".to_string()),
                error: String::new(),
            },
        );
        let PluginResponse::Effect {
            request: yrchat_plugin_sdk::HostRequest::CharacterEmotion(request),
            continuation,
        } = response
        else {
            panic!("character reaction should request a tachie emotion change");
        };
        assert_eq!(request.emotion, "开心");

        let completed = plugin.resume(
            continuation,
            PluginHostResult {
                ok: true,
                value: Value::Null,
                error: String::new(),
            },
        );
        assert!(matches!(
            completed,
            PluginResponse::Complete(value)
                if value["comment"] == "一眼就被我看出来啦！"
                    && value["result"] == "正确"
        ));
    }
}
