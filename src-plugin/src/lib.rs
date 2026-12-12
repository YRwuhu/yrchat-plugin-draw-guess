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
    generation: u64,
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
    Topic {
        generation: u64,
    },
    Vision {
        generation: u64,
        answer: String,
    },
    Comment {
        generation: u64,
        answer: String,
        guess: String,
        abstract_level: String,
        result: String,
    },
    TachieEmotion {
        generation: u64,
        answer: String,
        guess: String,
        abstract_level: String,
        result: String,
        comment: String,
        emotion: String,
    },
}

#[derive(Deserialize)]
struct VisionGuess {
    #[serde(default)]
    guess: String,
    #[serde(default)]
    is_correct: Option<bool>,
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
        .replace(['·', '(', ')', '（', '）'], " ")
        .trim()
        .chars()
        .take(16)
        .collect()
}

/// Topic categories the UI offers; anything else falls back to "任意".
const CATEGORIES: [&str; 6] = ["任意", "动物", "食物", "日常用品", "自然", "交通"];

/// Resolves the requested topic category against the whitelist.
fn requested_category(payload: &Value) -> &'static str {
    let requested = payload
        .get("category")
        .and_then(Value::as_str)
        .unwrap_or_default();
    CATEGORIES
        .iter()
        .copied()
        .find(|category| *category == requested)
        .unwrap_or("任意")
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
        '。' | '，'
            | ','
            | '！'
            | '!'
            | '？'
            | '?'
            | '；'
            | ';'
            | '、'
            | '…'
            | '·'
            | '.'
            | '`'
            | '"'
            | '\''
            | '“'
            | '”'
            | '‘'
            | '’'
            | '('
            | ')'
            | '（'
            | '）'
            | '-'
            | '_'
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

fn judge_guess(answer: &str, vision: &VisionGuess) -> &'static str {
    if !fold_answer(answer).is_empty() && fold_answer(&vision.guess) == fold_answer(answer) {
        return "correct";
    }
    match vision.is_correct {
        Some(true) => "correct",
        Some(false) if !vision.confidence.eq_ignore_ascii_case("low") => "wrong",
        _ => "unknown",
    }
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
    generation: u64,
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
        "你正在以当前角色本人的人格、口癖和说话风格参加你画我猜。严格遵循宿主提供的角色设定，但本次只输出两段内容，格式必须为：心情|中文。心情必须选择宿主提供的立绘表情名之一；中文是一句自然、简短的角色评论。不要输出日语，不要解释规则，不要使用通用旁白或系统口吻，也不要添加 JSON、Markdown 或其他内容。评论里不要使用中点、括号，也不要使用全大写的英文单词。".to_string(),
        format!("你猜这幅画是‘{guess}’（{abstract_level}）。答案是‘{answer}’，你猜{result_zh}了。请以角色本人语气评价。"),
        true,
        Continuation::Comment { generation, answer, guess, abstract_level, result },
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
    serde_json::from_str(clean).map_err(|_| "没能读懂识别结果，请再提交一次".to_string())
}

/// Strips characters and all-caps words the UI must never show.
fn sanitize_comment(text: &str, limit: usize) -> String {
    strip_caps_words(
        &text.replace(['\r', '\n', '"', '“', '”', '·', '(', ')', '（', '）'], " "),
    )
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
    .chars()
    .take(limit)
    .collect()
}

/// Drops runs of two or more consecutive ASCII capitals that form a whole
/// word. A capital run followed by an ASCII lowercase letter is a mixed-case
/// word such as a character name and is kept, as are single capitals.
fn strip_caps_words(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut kept = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index].is_ascii_uppercase() {
            let start = index;
            while index < chars.len() && chars[index].is_ascii_uppercase() {
                index += 1;
            }
            let mixed_case = chars
                .get(index)
                .is_some_and(|next| next.is_ascii_lowercase());
            if index - start == 1 || mixed_case {
                kept.extend(chars[start..index].iter());
            }
            continue;
        }
        kept.push(chars[index]);
        index += 1;
    }
    kept
}

fn parse_character_reaction(value: &str) -> (String, String) {
    let cleaned = value.trim().trim_matches('`').replace(['\r', '\n'], "");
    let (emotion, comment) = parse_reaction_parts(&cleaned);
    let emotion = emotion.trim().trim_matches(['"', '\'', '“', '”']);
    (
        if emotion.is_empty() || emotion.chars().count() > 24 {
            "正常".to_string()
        } else {
            emotion.to_string()
        },
        sanitize_comment(&comment, 60),
    )
}

fn parse_reaction_parts(cleaned: &str) -> (String, String) {
    // Some models wrap the reaction in a JSON object.
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(cleaned) {
        let emotion = map.get("emotion").and_then(Value::as_str).unwrap_or("正常");
        let comment = map
            .get("comment")
            .and_then(Value::as_str)
            .unwrap_or_default();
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
    emotion: String,
) -> PluginResponse<Continuation> {
    PluginResponse::complete(json!({
        "guess": guess,
        "answer": answer,
        "result": result,
        "comment": comment,
        "abstract_level": abstract_level,
        "emotion": emotion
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
                self.generation = self.generation.wrapping_add(1).max(1);
                self.answer = None;
                self.last_result = None;
                let category = requested_category(&payload);
                let system = if category == "任意" {
                    "你正在主持你画我猜。只输出一个常见中文名词作为题目，不要解释或添加标点。"
                        .to_string()
                } else {
                    format!("你正在主持你画我猜。只输出一个属于「{category}」类别的常见中文名词作为题目，不要解释或添加标点。")
                };
                ai_chat(
                    system,
                    "出题".to_string(),
                    false,
                    Continuation::Topic {
                        generation: self.generation,
                    },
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
                        system: "你正在主持你画我猜。先独立识别图中手绘的内容，再将猜测与给出的标准答案比较。仅根据画面作判断，不能因为看到标准答案就臆造图像细节。只返回 JSON：{\"guess\":\"你看到的物品名\",\"is_correct\":true或false,\"confidence\":\"high或low\",\"abstract_level\":\"简单/中等/抽象\"}。如果画面看不清，guess 留空、is_correct 为 false、confidence 为 low。".to_string(),
                        user: format!("请识别这幅画。标准答案是：{answer}。"),
                        image,
                    },
                    Continuation::Vision {
                        generation: self.generation,
                        answer,
                    },
                )
            }
            "comment" => {
                let Some(context) = self.last_result.clone() else {
                    return PluginResponse::error("当前没有可评论的回合");
                };
                comment_effect(
                    self.generation,
                    context.answer,
                    context.guess,
                    context.abstract_level,
                    context.result,
                )
            }
            "reset_round" => {
                self.generation = self.generation.wrapping_add(1).max(1);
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
        let generation = match &continuation {
            Continuation::Topic { generation }
            | Continuation::Vision { generation, .. }
            | Continuation::Comment { generation, .. }
            | Continuation::TachieEmotion { generation, .. } => *generation,
        };
        if generation != self.generation {
            return PluginResponse::error("本回合已结束");
        }
        if !result.ok {
            if !matches!(
                &continuation,
                Continuation::Comment { .. } | Continuation::TachieEmotion { .. }
            ) {
                // A failed round service ends the active drawing round.
                self.answer = None;
            }
            return PluginResponse::error(if result.error.is_empty() {
                "宿主服务调用失败".to_string()
            } else {
                result.error
            });
        }
        match continuation {
            Continuation::Topic { .. } => {
                let answer = normalize_topic(result.value.as_str().unwrap_or_default().trim());
                if answer.is_empty() {
                    return PluginResponse::error("未获取到题目");
                }
                self.answer = Some(answer.clone());
                PluginResponse::complete(Value::String(answer))
            }
            Continuation::Vision {
                generation: _,
                answer,
            } => {
                let vision = match parse_vision(&result.value) {
                    Ok(vision) => vision,
                    Err(error) => return PluginResponse::error(error),
                };
                let result_text = judge_guess(&answer, &vision).to_string();
                self.answer = None;
                self.last_result = (result_text != "unknown").then(|| RoundResult {
                    answer: answer.clone(),
                    guess: vision.guess.clone(),
                    abstract_level: vision.abstract_level.clone(),
                    result: result_text.clone(),
                });
                complete_result(
                    answer,
                    vision.guess,
                    vision.abstract_level,
                    result_text,
                    String::new(),
                    "正常".to_string(),
                )
            }
            Continuation::Comment {
                generation,
                answer,
                guess,
                abstract_level,
                result: result_text,
            } => {
                let (emotion, comment) =
                    parse_character_reaction(result.value.as_str().unwrap_or_default());
                self.last_result = None;
                PluginResponse::character_emotion(
                    CharacterEmotionRequest {
                        emotion: emotion.clone(),
                    },
                    Continuation::TachieEmotion {
                        generation,
                        answer,
                        guess,
                        abstract_level,
                        result: result_text,
                        comment,
                        emotion,
                    },
                )
            }
            Continuation::TachieEmotion {
                generation: _,
                answer,
                guess,
                abstract_level,
                result,
                comment,
                emotion,
            } => complete_result(
                answer,
                guess,
                abstract_level,
                result,
                // The comment already passed through the sanitizer when the
                // reaction was parsed; running it again is idempotent and
                // guards any path that reaches here unsanitized.
                sanitize_comment(&comment, 60),
                emotion,
            ),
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
        let PluginResponse::Effect { continuation, .. } = plugin.handle("start_round", json!({}))
        else {
            panic!("starting a round should request a topic");
        };
        let topic = plugin.resume(
            continuation,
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
    fn stale_topic_response_cannot_replace_the_current_round() {
        let mut plugin = DrawGuessPlugin::default();
        let PluginResponse::Effect {
            continuation: old_topic,
            ..
        } = plugin.handle("start_round", json!({}))
        else {
            panic!("starting a round should request a topic");
        };
        let PluginResponse::Effect {
            continuation: current_topic,
            ..
        } = plugin.handle("start_round", json!({}))
        else {
            panic!("starting a round should request a topic");
        };

        assert!(matches!(
            plugin.resume(
                old_topic,
                PluginHostResult {
                    ok: true,
                    value: Value::String("旧题目".to_string()),
                    error: String::new(),
                }
            ),
            PluginResponse::Error(_)
        ));
        let _ = plugin.resume(
            current_topic,
            PluginHostResult {
                ok: true,
                value: Value::String("当前题目".to_string()),
                error: String::new(),
            },
        );
        assert!(matches!(
            plugin.handle("context", Value::Null),
            PluginResponse::Complete(value)
                if value.as_str().is_some_and(|context| context.contains("当前题目"))
        ));
    }

    #[test]
    fn normalizes_topics_and_folds_answers() {
        assert_eq!(normalize_topic("题目是：\"苹果\"。\n不要解释"), "苹果");
        assert_eq!(fold_answer("苹果。"), fold_answer("苹果"));
        assert_eq!(fold_answer("ＴＶ"), fold_answer("tv"));
    }

    #[test]
    fn normalizes_topics_without_banned_characters() {
        assert_eq!(normalize_topic("题目是：\"苹果\"。"), "苹果");
        let topic = normalize_topic("太阳（简单）");
        assert_eq!(topic, "太阳 简单");
        assert!(!topic.contains(['·', '(', ')', '（', '）']));
    }

    #[test]
    fn sanitizes_comments_before_they_reach_the_ui() {
        let cleaned = sanitize_comment("这画 AI 都认不出（真的）· 抽象", 60);
        assert!(!cleaned.contains("AI"));
        assert!(!cleaned.contains(['·', '(', ')', '（', '）']));
        assert!(sanitize_comment("YRChat 觉得很像", 60).contains("YRChat"));
    }

    #[test]
    fn tolerates_llm_output_variants() {
        let vision = parse_vision(&Value::String(
            "```json\n{\"guess\":\"猫\",\"is_correct\":true,\"confidence\":\"high\",\"abstract_level\":\"简单\"}\n```".to_string()
        ))
        .expect("multimodal JSON response should parse");
        assert_eq!(judge_guess("小猫", &vision), "correct");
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
    fn multimodal_guess_completes_the_main_chain_and_comment_runs_as_a_bypass() {
        let mut plugin = DrawGuessPlugin::default();
        plugin.resume(
            Continuation::Topic { generation: 0 },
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
        let completed = plugin.resume(
            Continuation::Vision {
                generation: 0,
                answer: "苹果".to_string(),
            },
            PluginHostResult {
                ok: true,
                value: Value::String(
                    "{\"guess\":\"红苹果\",\"is_correct\":true,\"confidence\":\"high\",\"abstract_level\":\"简单\"}"
                        .to_string(),
                ),
                error: String::new(),
            },
        );
        let PluginResponse::Complete(value) = completed else {
            panic!("multimodal vision should complete the main chain");
        };
        assert_eq!(value["result"], "correct");
        assert_eq!(value["comment"], "");
        assert!(
            plugin.last_result.is_some(),
            "comment context must be retained"
        );

        // The async comment bypass consumes the retained context.
        let PluginResponse::Effect { continuation, .. } = plugin.handle("comment", json!({}))
        else {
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
        assert!(
            plugin.last_result.is_none(),
            "comment context must be consumed"
        );
    }

    #[test]
    fn exact_vision_guess_is_judged_from_the_multimodal_response() {
        let mut plugin = DrawGuessPlugin::default();
        plugin.resume(
            Continuation::Topic { generation: 0 },
            PluginHostResult {
                ok: true,
                value: Value::String("苹果".to_string()),
                error: String::new(),
            },
        );
        // An exact guess overrides a contradictory verdict in the same response.
        let completed = plugin.resume(
            Continuation::Vision {
                generation: 0,
                answer: "苹果".to_string(),
            },
            PluginHostResult {
                ok: true,
                value: Value::String(
                    "{\"guess\":\"苹果。\",\"is_correct\":false,\"confidence\":\"high\",\"abstract_level\":\"简单\"}"
                        .to_string(),
                ),
                error: String::new(),
            },
        );
        let PluginResponse::Complete(value) = completed else {
            panic!("exact guess should complete from the multimodal response");
        };
        assert_eq!(value["result"], "correct");
        assert!(
            plugin.last_result.is_some(),
            "comment context must be retained"
        );

        // An exact guess is still correct when the model marked it low-confidence.
        plugin.resume(
            Continuation::Topic { generation: 0 },
            PluginHostResult {
                ok: true,
                value: Value::String("月亮".to_string()),
                error: String::new(),
            },
        );
        let completed = plugin.resume(
            Continuation::Vision {
                generation: 0,
                answer: "月亮".to_string(),
            },
            PluginHostResult {
                ok: true,
                value: Value::String(
                    "{\"guess\":\"月亮\",\"is_correct\":false,\"confidence\":\"low\",\"abstract_level\":\"简单\"}"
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
                generation: 0,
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

    #[test]
    fn stale_comment_from_previous_round_preserves_the_new_answer() {
        let mut plugin = DrawGuessPlugin::default();
        let PluginResponse::Effect {
            continuation: first_topic,
            ..
        } = plugin.handle("start_round", json!({}))
        else {
            panic!("starting a round should request a topic");
        };
        let _ = plugin.resume(
            first_topic,
            PluginHostResult {
                ok: true,
                value: Value::String("苹果".to_string()),
                error: String::new(),
            },
        );
        let PluginResponse::Effect {
            continuation: vision,
            ..
        } = plugin.handle(
            "submit_drawing",
            json!({ "imageB64": "data:image/png;base64,AQID" }),
        )
        else {
            panic!("submitting a drawing should request vision");
        };
        let _ = plugin.resume(
            vision,
            PluginHostResult {
                ok: true,
                value: Value::String(
                    r#"{"guess":"苹果","confidence":"high","abstract_level":"简单"}"#.to_string(),
                ),
                error: String::new(),
            },
        );
        let PluginResponse::Effect {
            continuation: previous_comment,
            ..
        } = plugin.handle("comment", Value::Null)
        else {
            panic!("completed round should allow a character comment");
        };
        let PluginResponse::Effect {
            continuation: failed_previous_comment,
            ..
        } = plugin.handle("comment", Value::Null)
        else {
            panic!("completed round should allow another pending comment");
        };

        let PluginResponse::Effect {
            continuation: next_topic,
            ..
        } = plugin.handle("start_round", json!({}))
        else {
            panic!("starting the next round should request a topic");
        };
        let _ = plugin.resume(
            next_topic,
            PluginHostResult {
                ok: true,
                value: Value::String("香蕉".to_string()),
                error: String::new(),
            },
        );

        let _ = plugin.resume(
            previous_comment,
            PluginHostResult {
                ok: true,
                value: Value::String("开心|上一题的延迟评论".to_string()),
                error: String::new(),
            },
        );
        let _ = plugin.resume(
            failed_previous_comment,
            PluginHostResult {
                ok: false,
                value: Value::Null,
                error: "comment service unavailable".to_string(),
            },
        );
        assert!(matches!(
            plugin.handle("context", Value::Null),
            PluginResponse::Complete(value)
                if value.as_str().is_some_and(|context| context.contains("香蕉"))
        ));
    }
}
