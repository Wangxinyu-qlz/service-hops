//! Java HTTP clients and FastAPI endpoints share the frontend route matcher.
use crate::{Role, Site, Source, http, mask_comments, mask_strings};
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

pub const SEARCH: &str = r#"\.(getForObject|getForEntity|postForObject|postForEntity|postForLocation|patchForObject|postJson|getJson|exchange)\s*\(|[Rr]estTemplate|String\s+([A-Z][A-Z0-9_]*_)?(PATH|URI|URL|ENDPOINT)\s*=\s*"/"#;

static FAST_API: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?m)^[ \t]*@\w+\.(get|post|put|patch|delete)\s*\(\s*(?:path\s*=\s*)?['"](/[^'"\n]*)['"]"#,
        r"[^)]*\)\s*(?:async\s+)?def\s+(\w+)\s*\("
    ))
    .unwrap()
});
static CLIENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\.(getForObject|getForEntity|postForObject|postForEntity|postForLocation|",
        r"patchForObject|postJson|getJson|exchange|put|delete)\s*\("
    ))
    .unwrap()
});
static ASSIGN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:String|URI|var)\s+(\w+)\s*=\s*([^;]+);").unwrap());
static CONSTANT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"\bString\s+((?:[A-Z][A-Z0-9_]*_)?(?:PATH|URI|URL|ENDPOINT))\s*=\s*"(/[^"\s]+)"\s*;"#,
    )
    .unwrap()
});
static REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\+)\s*(\w+\.[A-Z][A-Z0-9_]*)\s*$").unwrap());

fn unwrap_uri(s: &str) -> &str {
    s.strip_prefix("URI.create(")
        .or_else(|| s.strip_prefix("new URI("))
        .and_then(|arg| arg.strip_suffix(')'))
        .map(str::trim)
        .unwrap_or(s)
}

pub fn scan(src: &Source) -> Vec<Site> {
    if src.path.ends_with(".py") {
        return FAST_API
            .captures_iter(&src.text)
            .map(|cap| {
                let name = cap.get(3).unwrap();
                let mut endpoint = src.site(name.start(), Role::Implementation, name.as_str());
                endpoint.verb = cap[1].to_ascii_uppercase();
                endpoint.route = cap[2].into();
                endpoint
            })
            .collect();
    }
    if !src.path.ends_with(".java")
        || (!CLIENT.is_match(&src.text) && !CONSTANT.is_match(&src.text))
    {
        return Vec::new();
    }
    let text = mask_comments(&src.text);
    let code = mask_strings(&text);
    let mut sites = Vec::new();
    let class = src
        .path
        .rsplit(['/', '\\'])
        .next()
        .unwrap()
        .trim_end_matches(".java");
    for cap in CONSTANT.captures_iter(&text) {
        let name = cap.get(1).unwrap();
        if code.as_bytes()[name.start()] == b' ' {
            continue;
        }
        let id = format!("{class}.{}", name.as_str());
        let mut def = src.site(name.start(), Role::Http, format!("{id} · {}", &cap[2]));
        def.key = format!("def:java:{id}");
        def.route = cap[2].into();
        sites.push(def);
    }
    let mut locals = HashMap::new();
    let mut assignments = ASSIGN.captures_iter(&text).peekable();
    let rest_template = code.contains("RestTemplate") || code.contains("restTemplate");
    for call in CLIENT.captures_iter(&code) {
        let method = call.get(1).unwrap();
        if matches!(method.as_str(), "put" | "delete") && !rest_template {
            continue;
        }
        let start = call.get(0).unwrap().end();
        let args = http::parts(&text[start..], &code[start..], b',');
        let verb = match method.as_str() {
            "exchange" => match args.get(1).and_then(|arg| arg.strip_prefix("HttpMethod.")) {
                Some(value) => value,
                None => continue,
            },
            "getForObject" | "getForEntity" | "getJson" => "GET",
            "postForObject" | "postForEntity" | "postForLocation" | "postJson" => "POST",
            "patchForObject" => "PATCH",
            value => value,
        };
        while let Some(a) = assignments.next_if(|a| a.get(0).unwrap().end() <= start) {
            locals.insert(a.get(1).unwrap().as_str(), a.get(2).unwrap());
        }
        let url = unwrap_uri(args[0]);
        let local = locals
            .get(url)
            .filter(|a| http::in_scope(&code[a.end()..start]));
        let expr = local.map(|v| unwrap_uri(v.as_str().trim())).unwrap_or(url);
        let mut site = src.site(method.start(), Role::Http, method.as_str());
        site.verb = verb.to_ascii_uppercase();
        if let Some(reference) = REF.captures(expr) {
            site.key = format!("java:{}", &reference[1]);
            if let Some(assignment) = local {
                let pos = assignment.start() + assignment.as_str().find(&reference[1]).unwrap();
                let mut usage = src.site(pos, Role::Http, &reference[1]);
                usage.key = site.key.clone();
                usage.verb = site.verb.clone();
                sites.push(usage);
            }
        } else if let Some((_, route)) =
            http::url_expr(expr).filter(|(_, path)| path.starts_with('/'))
        {
            site.label = format!("{} {route}", site.verb);
            site.route = route;
        } else {
            continue;
        }
        sites.push(site);
    }
    sites
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> Source {
        Source {
            path: path.into(),
            service: if path.ends_with(".java") {
                "backend"
            } else {
                "worker"
            }
            .into(),
            text: text.into(),
        }
    }

    #[test]
    fn java_constant_to_fastapi() {
        let files = [
            file(
                "Paths.java",
                r#"interface Paths { String BATCH_PATH = "/api/batch/process"; String TITLE = "/tmp"; }"#,
            ),
            file(
                "Client.java",
                r#"
                String url = StrUtil.removeSuffix(config.getUrl(), "/") + Paths.BATCH_PATH;
                return client.getObject().postJson(URI.create(url), body, opts);"#,
            ),
            file(
                "main.py",
                "@app.post('/api/batch/process', response_model=Result)\nasync def batch(req: Request): pass",
            ),
        ];
        let mut sites = files.iter().flat_map(scan).collect::<Vec<_>>();
        http::resolve(&mut sites);
        assert_eq!(sites.len(), 4);
        let endpoint = sites
            .iter()
            .find(|s| s.role == Role::Implementation)
            .unwrap();
        assert_eq!((endpoint.line, endpoint.column), (1, 10));
        let search = Regex::new(SEARCH).unwrap();
        for site in sites.iter().filter(|s| s.role == Role::Http) {
            assert!(http::score(site, endpoint) > 0);
            assert!(search.is_match(&files.iter().find(|f| f.path == site.path).unwrap().text));
        }
    }

    #[test]
    fn rest_template_respects_http_method() {
        let calls = scan(&file(
            "Client.java",
            r#"
            // restTemplate.postForObject("/ignored", body, Result.class);
            restTemplate.getForObject(base + "/orders/" + id, Order.class);
            restTemplate.exchange("http://localhost:8030/orders/4", HttpMethod.PUT, body, Result.class);"#,
        ));
        let endpoints = scan(&file(
            "api.py",
            "@router.get(path='/orders/{id}')\ndef find(id): pass",
        ));
        assert_eq!(calls.len(), 2);
        assert!(http::score(&calls[0], &endpoints[0]) > 0);
        assert_eq!(http::score(&calls[1], &endpoints[0]), 0);
    }
}
