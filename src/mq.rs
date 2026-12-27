//! Match RocketMQ destinations independently of consumer groups and Java method names.
use crate::{Role, Site, Source, mask_comments, mask_strings};
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

pub const SEARCH: &str = r"(?i:rocketmq)|DefaultMQ|\bString\s+\w*(?:TOPIC|TAG)\w*\s*=|(?:class|interface)\s+\w*(?:Topic|Tag)";

static CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"@(?:[\w.]+\.)?(RocketMQMessageListener)\s*\(|\b(\w+)\s*\.\s*((?:syncSend|asyncSend|sendOneWay)\w*|send|convertAndSend|sendMessageInTransaction|subscribe|equals)\s*\(").unwrap()
});
static DECL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([A-Z]\w*)\s+(\w+)\s*([,;=)])").unwrap());
static STRING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bString\s+(\w+)\s*=([^;]+);").unwrap());
static PART: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*("(?:\\.|[^"\\])*"|[\w.]+)\s*(\+|$)"#).unwrap());
static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"«([\w.]+)»").unwrap());

struct Names<'a> {
    package: &'a str,
    class: &'a str,
    imports: HashMap<&'a str, &'a str>,
    types: HashMap<&'a str, &'a str>,
}

impl<'a> Names<'a> {
    fn new(code: &'a str) -> Self {
        static PACKAGE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\bpackage\s+([\w.]+)\s*;").unwrap());
        static CLASS: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\b(?:class|interface|record|enum)\s+(\w+)").unwrap());
        static IMPORT: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\bimport\s+(?:static\s+)?([\w.]+)\s*;").unwrap());
        let name = |re: &Regex| {
            re.captures(code)
                .and_then(|c| c.get(1))
                .map_or("", |m| m.as_str())
        };
        let imports = IMPORT
            .captures_iter(code)
            .filter_map(|c| {
                let path = c.get(1)?.as_str();
                Some((path.rsplit('.').next()?, path))
            })
            .collect();
        let types = DECL
            .captures_iter(code)
            // A string method parameter named 'topic' alone cannot identify a destination.
            .filter(|c| &c[1] != "String" || &c[3] == "=")
            .map(|c| (c.get(2).unwrap().as_str(), c.get(1).unwrap().as_str()))
            .collect();
        Self {
            package: name(&PACKAGE),
            class: name(&CLASS),
            imports,
            types,
        }
    }

    fn qualify(&self, name: &str) -> String {
        let (owner, suffix) = name.split_once('.').unwrap_or((name, ""));
        if let Some(full) = self.imports.get(owner) {
            return format!("{full}{}", &name[owner.len()..]);
        }
        let prefix = if self.package.is_empty() {
            String::new()
        } else {
            format!("{}.", self.package)
        };
        if suffix.is_empty() {
            format!("{prefix}{}.{name}", self.class)
        } else if owner.starts_with(char::is_uppercase) {
            format!("{prefix}{name}")
        } else {
            name.into()
        }
    }

    // Keep references qualified until all candidate source files are available.
    fn value(&self, mut expr: &str) -> Option<String> {
        let mut result = String::new();
        loop {
            let c = PART.captures(expr)?;
            let part = &c[1];
            if part.starts_with('"') {
                result.push_str(&serde_json::from_str::<String>(part).ok()?);
            } else if part.rsplit('.').next()?.starts_with(char::is_uppercase)
                || self.types.get(part) == Some(&"String")
            {
                result.push_str(&format!("«{}»", self.qualify(part)));
            } else {
                return None;
            }
            if &c[2] != "+" {
                return Some(result);
            }
            expr = &expr[c.get(0)?.end()..];
        }
    }

    // A factory can depend on runtime configuration. Compare only the typed
    // expression inside one service, without inferring a physical broker topic.
    fn factory(&self, expr: &str) -> Option<String> {
        let compact: String = expr.split_whitespace().collect();
        let (variable, args) = compact.split_once(".topic(")?;
        let owner = self.types.get(variable)?;
        args.ends_with(')')
            .then(|| format!("≈{owner}.topic({args}"))
    }
}

// 'code' masks strings and comments but keeps byte offsets. Nested calls and
// string literals containing commas do not split up a single argument.
fn arguments<'a>(text: &'a str, code: &str, mut start: usize) -> Option<Vec<&'a str>> {
    let mut parts = vec![];
    let mut depth = 0usize;
    for (i, &ch) in code.as_bytes().iter().enumerate().skip(start) {
        match ch {
            b'(' | b'[' | b'{' => depth += 1,
            b',' | b')' if depth == 0 => {
                parts.push(text[start..i].trim());
                if ch == b')' {
                    return Some(parts);
                }
                start = i + 1;
            }
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b';' if depth == 0 => return None,
            _ => (),
        }
    }
    None
}

fn message<'a>(
    text: &'a str,
    code: &str,
    before: usize,
    arg: &'a str,
) -> Option<(&'a str, &'a str)> {
    static NEW: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:(\w+)\s*=\s*)?new\s+Message\s*\(").unwrap());
    static TAGS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(\w+)\s*\.\s*setTags\s*\(").unwrap());
    let inline = arg.starts_with("new ");
    let (text, code) = if inline {
        let start = text[before..].find(arg)? + before;
        (arg, &code[start..start + arg.len()])
    } else {
        (&text[..before], &code[..before])
    };
    let new = NEW
        .captures_iter(code)
        .filter(|c| inline || c.get(1).is_some_and(|m| m.as_str() == arg))
        .last()?
        .get(0)?
        .end();
    let args = arguments(text, code, new)?;
    let tag = TAGS
        .captures_iter(&code[new..])
        .filter(|c| &c[1] == arg)
        .last()
        .and_then(|c| {
            arguments(text, code, new + c.get(0)?.end())?
                .first()
                .copied()
        })
        .or_else(|| (args.len() >= 3).then(|| args[1]))
        .unwrap_or("");
    Some((args[0], tag))
}

fn annotation<'a>(args: &[&'a str], key: &str) -> Option<&'a str> {
    args.iter().find_map(|arg| {
        let (name, value) = arg.split_once('=')?;
        (name.trim() == key).then(|| value.trim())
    })
}

pub fn scan(src: &Source) -> Vec<Site> {
    static ROCKET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("(?i:rocketmq)|DefaultMQ").unwrap());
    if !src.path.ends_with(".java") || !ROCKET.is_match(&src.text) {
        return vec![];
    }
    let code = mask_strings(&src.text);
    if !ROCKET.is_match(&code) {
        return vec![];
    }
    let text = mask_comments(&src.text);
    let names = Names::new(&code);
    let mut sites = vec![];
    for c in CALL.captures_iter(&code) {
        let call = c.get(0).unwrap();
        let Some(args) = arguments(&text, &code, call.end()) else {
            continue;
        };
        let name = c.get(1).or_else(|| c.get(3)).unwrap();
        let receiver = c.get(2).map_or("", |m| m.as_str());
        let ty = names
            .types
            .get(receiver)
            .copied()
            .unwrap_or(receiver)
            .to_ascii_lowercase();
        let (role, topic, tag) = match name.as_str() {
            "RocketMQMessageListener" => {
                if annotation(&args, "selectorType").is_some_and(|s| s.ends_with("SQL92")) {
                    continue;
                }
                let Some(topic) = annotation(&args, "topic") else {
                    continue;
                };
                (
                    Role::Consumer,
                    topic,
                    annotation(&args, "selectorExpression").unwrap_or(""),
                )
            }
            "subscribe"
                if ty.contains("mq")
                    || matches!(ty.as_str(), "consumer" | "defaultlitepullconsumer") =>
            {
                let selector = args.get(1).copied().unwrap_or("");
                let tag = selector
                    .strip_prefix("MessageSelector.byTag(")
                    .and_then(|s| s.strip_suffix(')'))
                    .unwrap_or(selector);
                (Role::Consumer, args[0], tag)
            }
            "equals"
                if receiver.to_ascii_lowercase().ends_with("topic")
                    && code.contains("MessageExt")
                    && names.factory(args[0]).is_some() =>
            {
                (Role::Consumer, args[0], "")
            }
            "send"
                if ty.ends_with("rocketmqpublisher")
                    && args.len() >= 3
                    && names.factory(args[1]).is_some() =>
            {
                (Role::Producer, args[1], args[2])
            }
            "send" | "sendMessageInTransaction" if ty.contains("producer") => {
                let Some((topic, tag)) = message(&text, &code, call.start(), args[0]) else {
                    continue;
                };
                (Role::Producer, topic, tag)
            }
            "subscribe" | "equals" => continue,
            _ if ty.contains("rocketmq") => (Role::Producer, args[0], ""),
            _ => continue,
        };
        let Some(key) = names.value(topic).or_else(|| names.factory(topic)) else {
            continue;
        };
        let label = match name.as_str() {
            "equals" => "Topic 分发",
            "RocketMQMessageListener" => "@RocketMQMessageListener",
            other => other,
        };
        let mut site = src.site(name.start(), role, label);
        site.key = key;
        if !matches!(tag, "" | "null") {
            site.tag = names.value(tag).unwrap_or_else(|| "?".into());
        }
        split_destination(&mut site);
        sites.push(site);
    }
    sites
}

fn split_destination(site: &mut Site) {
    if site.role == Role::Producer && site.tag.is_empty() {
        // Ignore colons inside Spring property placeholders.
        let mut depth = 0usize;
        for (i, byte) in site.key.bytes().enumerate() {
            match byte {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                b':' if depth == 0 => {
                    site.tag = site.key.split_off(i + 1);
                    site.key.pop();
                    break;
                }
                _ => (),
            }
        }
    }
}

/// Resolve literal and concatenated Java constants independent of file discovery order.
pub fn resolve(sites: &mut [Site], files: &[Source]) {
    let mut mq: Vec<_> = sites
        .iter_mut()
        .filter(|s| matches!(s.role, Role::Producer | Role::Consumer))
        .collect();
    if !mq
        .iter()
        .any(|s| s.key.contains('«') || s.tag.contains('«'))
    {
        return;
    }
    // Two services can contain different copies of the same constants class.
    // Prefer local definitions, and accept a shared definition only if unambiguous.
    let mut constants: HashMap<String, HashMap<&str, Option<String>>> = HashMap::new();
    for src in files {
        if !src.path.ends_with(".java") || !src.text.contains("String") {
            continue;
        }
        let code = mask_strings(&src.text);
        if !STRING.is_match(&code) {
            continue;
        }
        let names = Names::new(&code);
        let text = mask_comments(&src.text);
        for c in STRING.captures_iter(&code) {
            let expr = &text[c.get(2).unwrap().range()];
            let value = names.value(expr);
            let definitions = constants.entry(names.qualify(&c[1])).or_default();
            for scope in [src.service.as_str(), ""] {
                definitions
                    .entry(scope)
                    .and_modify(|old| {
                        if *old != value {
                            *old = None
                        }
                    })
                    .or_insert_with(|| value.clone());
            }
        }
    }
    for site in &mut mq {
        for (field, unknown) in [(&mut site.key, ""), (&mut site.tag, "?")] {
            for _ in 0..constants.len() {
                if !field.contains('«') || field.len() > 512 {
                    break;
                }
                let mut ambiguous = false;
                let expanded = REF
                    .replace_all(field, |c: &regex::Captures| {
                        match constants.get(&c[1]).and_then(|defs| {
                            defs.get(site.service.as_str()).or_else(|| defs.get(""))
                        }) {
                            Some(Some(value)) => value.clone(),
                            Some(None) => {
                                ambiguous = true;
                                String::new()
                            }
                            None => c[0].to_owned(),
                        }
                    })
                    .into_owned();
                if ambiguous {
                    *field = unknown.into();
                    break;
                }
                if expanded == *field {
                    break;
                }
                *field = expanded;
            }
        }
        split_destination(site);
    }
}

pub fn matches(a: &Site, b: &Site) -> bool {
    let (producer, consumer) = match (&a.role, &b.role) {
        (Role::Producer, Role::Consumer) => (a, b),
        (Role::Consumer, Role::Producer) => (b, a),
        _ => return false,
    };
    !a.key.is_empty()
        && a.key == b.key
        && (!a.key.starts_with('≈') || a.service == b.service)
        && (matches!(consumer.tag.trim(), "" | "*")
            || (!matches!(producer.tag.as_str(), "" | "?")
                && consumer.tag.split("||").any(|t| t.trim() == producer.tag)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(parts: &[&str]) -> Vec<Site> {
        let pattern = Regex::new(SEARCH).unwrap();
        let files: Vec<_> = parts
            .iter()
            .enumerate()
            .filter(|(_, text)| pattern.is_match(text))
            .map(|(i, text)| Source {
                service: "demo".into(),
                path: format!("{i}.java"),
                text: text.to_string(),
            })
            .collect();
        let mut sites: Vec<_> = files.iter().flat_map(scan).collect();
        resolve(&mut sites, &files);
        sites
    }

    #[test]
    fn template_selector_and_static_import() {
        let sites = index(&[
            r#"package shop; import static api.Topics.ORDER;
            class Sender { RocketMQTemplate mq;
                void send() { mq.syncSend(ORDER + ":" + "paid", build(1, 2)); }
            }"#,
            r#"package pay; import api.Topics;
            @RocketMQMessageListener(
                consumerGroup = "a", topic = Topics.ORDER, selectorExpression = "created || paid")
            class Reader {}"#,
            r#"@RocketMQMessageListener(topic = "orders-v1", selectorExpression = "other") class Alt {}"#,
            r#"@RocketMQMessageListener(topic = "orders-v1") class Audit {}"#,
            r#"package api; interface Topics { String BASE = "orders"; String ORDER = BASE + "-v1"; }"#,
        ]);
        assert_eq!(sites.len(), 4);
        assert_eq!(sites[0].key, "orders-v1");
        assert_eq!(sites[0].tag, "paid");
        assert_eq!(sites[0].line, 2);
        assert_eq!(sites[1].line, 1);
        assert!(matches(&sites[0], &sites[1]) && matches(&sites[1], &sites[0]));
        assert!(!matches(&sites[0], &sites[2]));
        assert!(matches(&sites[0], &sites[3]));
        assert!(!matches(&sites[1], &sites[3]));
    }

    #[test]
    fn service_local_constants_override_ambiguous_workspace_names() {
        let files = [
            Source {path:"first/Keys.java".into(), service:"first".into(),
                text:r#"package app; class Keys { String TOPIC="orders"; }"#.into()},
            Source {path:"next/Keys.java".into(), service:"next".into(),
                text:r#"package app; class Keys { String TOPIC="returns"; }"#.into()},
            Source {path:"first/Sender.java".into(), service:"first".into(),
                text:r#"package app; class Sender { void send(){ rocketMQTemplate.syncSend(Keys.TOPIC, data); }}"#.into()},
            Source {path:"next/Reader.java".into(), service:"next".into(),
                text:r#"package app; @RocketMQMessageListener(topic=Keys.TOPIC) class Reader {}"#.into()},
        ];
        let mut sites: Vec<_> = files.iter().flat_map(scan).collect();
        resolve(&mut sites, &files);
        assert_eq!(sites[0].key, "orders");
        assert_eq!(sites[1].key, "returns");
        assert!(!matches(&sites[0], &sites[1]));
        let mut external: Vec<_> = files.iter().flat_map(scan).collect();
        for s in &mut external {
            s.service = "third".into();
        }
        resolve(&mut external, &files);
        assert!(!matches(&external[0], &external[1]));
    }

    #[test]
    fn native_message_inline_and_variable() {
        let sites = index(&[r#"class Gateway {
            DefaultMQProducer producer;
            DefaultMQPushConsumer consumer;
            void test() {
                var m = new Message("img", bytes);
                m.setTags("ok");
                producer.send(m);
                producer.send(new Message("img", "rejected", "id", encode("a,b")));
                consumer.subscribe("img", MessageSelector.byTag("ok"));
                consumer.subscribe("img", "*");
                consumer.subscribe("img-v2", "*");
            }
        }"#]);
        assert_eq!(sites.len(), 5);
        assert!(matches(&sites[0], &sites[2]));
        assert!(!matches(&sites[1], &sites[2]));
        assert!(matches(&sites[1], &sites[3]));
        assert!(!matches(&sites[0], &sites[4]));
    }

    #[test]
    fn spring_defaults_do_not_split_the_topic_or_selector() {
        let sites = index(&[
            r#"rocketMQTemplate.convertAndSend("${topic:default}:${tag:ok}", data);"#,
            r#"@RocketMQMessageListener(topic="${topic:default}", selectorExpression="${tag:ok}")"#,
        ]);
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0].key, "${topic:default}");
        assert!(matches(&sites[0], &sites[1]));
    }

    #[test]
    fn runtime_parameters_do_not_link_by_variable_name() {
        let sites = index(&[r#"class Relay {
            DefaultMQProducer producer;
            DefaultMQPushConsumer consumer;
            void emit(String topic) { producer.send(new Message(topic, body)); }
            void listen(String topic) { consumer.subscribe(topic, "*"); }
        }"#]);
        assert!(sites.is_empty());
    }

    #[test]
    fn wrapped_dispatch_is_scoped_to_same_service_and_expression() {
        let mut sites = index(&[
            r#"class Relay {
                RocketMqPublisher publisher;
                PipelineTopics topics;
                void send() {
                    publisher.send(cmd, topics.topic(Stage.OCR), "scan", key);
                    publisher.send(cmd, topics.topic(cmd.stage()), null, key);
                }
            }"#,
            r#"class Handlers {
                DefaultMQPushConsumer consumer;
                PipelineTopics dest;
                void deliver(MessageExt msg) {
                    if (!originalTopic.equals(dest.topic(Stage.OCR))) fail();
                    if (!originalTopic.equals(dest.topic(cmd.stage()))) fail();
                }
            }"#,
        ]);
        assert_eq!(sites.len(), 4);
        assert!(matches(&sites[0], &sites[2]));
        assert!(matches(&sites[1], &sites[3]));
        assert!(!matches(&sites[0], &sites[3]));
        sites[0].service = "other".into();
        assert!(!matches(&sites[0], &sites[2]));
    }

    #[test]
    fn skips_comments_strings_other_frameworks_sql_and_incomplete_code() {
        let sites = index(&[r#"class Example {
            RocketMQTemplate mq; KafkaTemplate kafka;
            // mq.syncSend("t", data);
            String text = "mq.send(topic, payload)";
            /* @RocketMQMessageListener(topic = "t") */
            kafka.send("t", data);
            @RocketMQMessageListener(topic = "t", selectorType = SelectorType.SQL92)
            mq.asyncSend("t", f(1,
        }"#]);
        assert!(sites.is_empty());
    }
}
