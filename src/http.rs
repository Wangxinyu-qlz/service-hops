//! Static HTTP references in Vue, TypeScript and JavaScript. API tables are
//! joined by frontend service, so two apps may use the same property names.
use crate::{Role, Site, Source, mask_comments, mask_strings};
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

pub const SEARCH: &str = r#"([Ff]etch|[Rr]equest|axios|http|ajax|\.(get|put|post|delete|patch|head|options))\s*[<(]|:\s*['"`](\$\{[^}]+\})?(/|https?://)"#;

static CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:\.(get|put|post|delete|patch|head|options)|",
        r"\b(?:[a-zA-Z_$0-9]*(?:[Ff]etch|[Rr]equest)|axios|http|ajax))",
        r"\s*(?:<[^;()\n]+>\s*)?\("
    ))
    .unwrap()
});
static API_TABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:const|let|var)\s+[a-zA-Z_$0-9]*(?i:api)\b").unwrap());
static API_ENTRY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"([a-zA-Z_$][a-zA-Z_$0-9]*)\s*:\s*"#,
        r#"(['"`](?:\$\{[^}\n]+\})?(?:/|https?://)[^'"`\n]*['"`])"#
    ))
    .unwrap()
});
static DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:const|let|var)\s+([a-zA-Z_$0-9]+)\s*(?::\s*string\s*)?=").unwrap()
});
static INTERPOLATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{([^}]+)\}").unwrap());

// The masked text has the same byte offsets as the source. Stop at the
// outer closing bracket, ignoring commas in e.g. replace(':id', value).
pub(crate) fn parts<'a>(text: &'a str, masked: &str, separator: u8) -> Vec<&'a str> {
    let (mut depth, mut start) = (0usize, 0);
    let mut result = Vec::new();
    for (i, ch) in masked.bytes().enumerate() {
        match ch {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth != 0 => depth -= 1,
            b')' | b']' | b'}' | b';' if depth == 0 => {
                result.push(text[start..i].trim());
                return result;
            }
            c if c == separator && depth == 0 => {
                result.push(text[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    result.push(text[start..].trim());
    result
}

fn unquote(s: &str) -> Option<&str> {
    let q = s.chars().next()?;
    if matches!(q, '\'' | '"' | '`') {
        return s.strip_prefix(q)?.strip_suffix(q);
    }
    None
}

// Don't reuse a local URL from a previous method or another branch.
pub(crate) fn in_scope(masked: &str) -> bool {
    let mut depth = 0;
    for ch in masked.bytes() {
        match ch {
            b'{' => depth += 1,
            b'}' if depth == 0 => return false,
            b'}' => depth -= 1,
            _ => {}
        }
    }
    true
}

fn options(s: &str) -> (&str, Option<&str>) {
    let mut url = "";
    let mut method = None;
    if let Some(body) = s.strip_prefix('{') {
        for field in parts(body, &mask_strings(body), b',') {
            if let Some((name, value)) = field.split_once(':') {
                match name.trim().trim_matches(['\'', '"']) {
                    "url" => url = value.trim(),
                    "method" => method = Some(unquote(value.trim()).unwrap_or("")),
                    _ => {}
                }
            }
        }
    }
    (url, method)
}

fn variable(expr: &str, key: &mut String, path: &mut String) {
    if key.is_empty() && path.is_empty() {
        // A leading environment-dependent base URL is outside the Spring
        // mapping. A leading reference to an API table is resolved later.
        if let Some((object, property)) = expr.trim().split_once('.')
            && object.to_ascii_lowercase().ends_with("api")
        {
            key.push_str(property.split('.').next().unwrap());
        }
    } else if !expr.contains('?') {
        path.push_str("{}");
    }
}

pub(crate) fn url_expr(expr: &str) -> Option<(String, String)> {
    let (mut key, mut path) = (String::new(), String::new());
    for part in parts(expr, &mask_strings(expr), b'+') {
        if let Some(literal) = unquote(part) {
            let mut i = 0;
            for capture in INTERPOLATION.captures_iter(literal) {
                let span = capture.get(0).unwrap();
                path.push_str(&literal[i..span.start()]);
                variable(&capture[1], &mut key, &mut path);
                i = span.end();
            }
            path.push_str(&literal[i..]);
        } else {
            variable(part, &mut key, &mut path);
        }
    }
    path.truncate(path.find(['?', '#']).unwrap_or(path.len()));
    if let Some(rest) = path
        .strip_prefix("https://")
        .or_else(|| path.strip_prefix("http://"))
    {
        path = rest[rest.find('/')?..].into();
    }
    (!key.is_empty() || path.starts_with('/')).then_some((key, path))
}

fn api_table(src: &Source, text: &str, code: &str, sites: &mut Vec<Site>) {
    // Ignore menu, icon and asset maps that also contain path-like values.
    let name = src.path.rsplit(['/', '\\']).next().unwrap_or_default();
    if !name.to_ascii_lowercase().contains("api") && !API_TABLE.is_match(code) {
        return;
    }
    for entry in API_ENTRY.captures_iter(text) {
        let name = entry.get(1).unwrap();
        if matches!(name.as_str(), "url" | "path" | "baseURL")
            || code.as_bytes()[name.start()] == b' '
        {
            continue;
        }
        if let Some((key, path)) = url_expr(&entry[2])
            && key.is_empty()
        {
            let mut site = src.site(
                name.start(),
                Role::Http,
                format!("{} · {path}", name.as_str()),
            );
            site.key = format!("def:{}", name.as_str());
            site.route = path;
            sites.push(site);
        }
    }
}

pub fn scan(src: &Source) -> Vec<Site> {
    let text = mask_comments(&src.text);
    let code = mask_strings(&text);
    let mut sites = Vec::new();
    api_table(src, &text, &code, &mut sites);
    let mut declarations = DECL.captures_iter(&code).peekable();
    let mut locals = HashMap::new();
    for call in CALL.captures_iter(&code) {
        let span = call.get(0).unwrap();
        let args = parts(&text[span.end()..], &code[span.end()..], b',');
        let config = args[0].starts_with('{');
        let (url, method) = options(if config {
            args[0]
        } else {
            args.get(1).copied().unwrap_or("")
        });
        let mut expr = if config { url } else { args[0] };
        while let Some(d) = declarations.next_if(|d| d.get(0).unwrap().end() <= span.start()) {
            locals.insert(d.get(1).unwrap().as_str(), d.get(0).unwrap().end());
        }
        if let Some(&offset) = locals.get(expr)
            && in_scope(&code[offset..span.start()])
        {
            expr = text[offset..span.start()]
                .trim_start()
                .split([';', '\n'])
                .next()
                .unwrap()
                .trim();
        }
        let Some((key, route)) = url_expr(expr) else {
            continue;
        };
        let verb = call
            .get(1)
            .map(|m| m.as_str())
            .or(method)
            .unwrap_or("GET")
            .to_ascii_uppercase();
        let offset = span.start() + usize::from(call.get(1).is_some());
        let label = format!("{verb} {key}{route}");
        let mut site = src.site(offset, Role::Http, label.trim_start());
        site.verb = verb;
        site.route = route;
        site.key = key;
        sites.push(site);
    }
    sites
}

// Each service has a separate table for frontend routes and Java path constants.
pub fn resolve(sites: &mut Vec<Site>) {
    let mut tables: HashMap<String, HashMap<String, String>> = HashMap::new();
    for site in sites.iter().filter(|site| site.role == Role::Http) {
        if let Some(key) = site.key.strip_prefix("def:") {
            // Different definitions with the same key are ambiguous. Retain
            // the definitions for navigation but don't guess at their users.
            tables
                .entry(site.service.clone())
                .or_default()
                .entry(key.to_owned())
                .and_modify(|path| {
                    if *path != site.route {
                        path.clear()
                    }
                })
                .or_insert_with(|| site.route.clone());
        }
    }
    sites.retain_mut(|site| {
        if site.role != Role::Http || site.key.is_empty() || site.key.starts_with("def:") {
            return true;
        }
        let Some(path) = tables
            .get(&site.service)
            .and_then(|table| table.get(&site.key))
            .filter(|path| !path.is_empty())
        else {
            return false;
        };
        site.route.insert_str(0, path);
        site.label = format!("{} {}", site.verb, site.route)
            .trim_start()
            .to_owned();
        true
    });
}

// A concrete literal beats a path variable, e.g. /orders/list vs /orders/{id}.
fn path_score(path: &str, route: &str) -> usize {
    let mut actual = path.split('/');
    let mut score = 1;
    for expected in route.split('/') {
        let Some(segment) = actual.next() else {
            return 0;
        };
        if expected.starts_with('{') && expected.ends_with('}') {
            if segment.is_empty() {
                return 0;
            }
        } else if expected == segment {
            score += 1;
        } else {
            return 0;
        }
    }
    if actual.next().is_none() { score } else { 0 }
}

pub fn score(call: &Site, implementation: &Site) -> usize {
    if !call.verb.is_empty() && !implementation.verb.is_empty() && call.verb != implementation.verb
    {
        return 0;
    }
    let path = call.route.trim_matches('/');
    let route = implementation.route.trim_matches('/');
    let mut best = path_score(path, route);
    // Allow common dev proxies and service-name gateways without matching
    // arbitrary unrelated URL suffixes.
    let proxied = path.strip_prefix("api/").unwrap_or(path);
    if path != proxied {
        best = best.max(path_score(proxied, route));
    }
    if let Some((service, tail)) = proxied.split_once('/')
        && service == implementation.service
    {
        best = best.max(path_score(tail, route));
    }
    if best == 0 {
        return 0;
    }
    best * 2 + usize::from(!call.verb.is_empty() && call.verb == implementation.verb)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frontend(service: &str, text: &str) -> Vec<Site> {
        assert!(Regex::new(SEARCH).unwrap().is_match(text));
        scan(&Source {
            path: "orders.vue".into(),
            service: service.into(),
            text: text.into(),
        })
    }

    fn implementation(verb: &str, route: &str) -> Site {
        let mut site = Source {
            service: "orders".into(),
            path: "Order.java".into(),
            text: String::new(),
        }
        .site(0, Role::Implementation, "orders");
        site.verb = verb.into();
        site.route = route.into();
        site
    }

    #[test]
    fn axios_fetch_and_vue() {
        let sites = frontend(
            "web",
            r#"<script setup lang="ts">
          // axios.post('/skipped')
          const example = "http.post('/ignored')"
          const result = await axios.get<Order>(`${baseUrl}/orders/${id}?fields=name`);
          request({ data: { method: 'get', types: [1,2] },
            method: 'post', url: '/orders' })
          fetch('http://localhost:8080/orders/' + id, {method: "DELETE"})
          const uri: string = '/orders/list'
          await $fetch(uri);
        </script>"#,
        );
        assert_eq!(sites.len(), 4);
        assert_eq!(sites[0].line, 3);
        for (site, (verb, path)) in sites.iter().zip([
            ("GET", "/orders/{id}"),
            ("POST", "/orders"),
            ("DELETE", "/orders/{id}"),
            ("GET", "/orders/list"),
        ]) {
            assert!(score(site, &implementation(verb, path)) > 0, "{site:?}");
        }
    }

    #[test]
    fn nuxt_tables_are_local_to_the_app() {
        let mut sites = frontend(
            "a",
            r#"
          useApiFetch(api.list, { method: 'POST' });
          const url = api.detail.replace(':id', encodeURIComponent(order.id))
          useOpsRequest(url)
          useApiFetch(`${api.orders}/${row.id}`, { method: 'delete' })
          useApiFetch(api.missing)
        "#,
        );
        sites.extend(frontend("b", "const api = {list: '/unrelated'}"));
        sites.extend(frontend("a", "const api = {list: `${apiBase}/orders/list`, orders: '/orders', detail: '/orders/:id'}"));
        resolve(&mut sites);
        assert_eq!(sites.len(), 7);
        assert_eq!(sites[0].route, "/orders/list");
        assert_eq!(sites[0].verb, "POST");
        assert!(score(&sites[1], &implementation("GET", "/orders/{id}")) > 0);
        assert_eq!(sites[2].verb, "DELETE");
        assert!(score(&sites[2], &implementation("DELETE", "/orders/{id}")) > 0);
        assert!(score(&sites[4], &implementation("POST", "/orders/list")) > 0);
    }

    #[test]
    fn ambiguous_api_references_are_not_guessed() {
        let mut sites = frontend("app", "const api = { list: '/users' }; fetch(api.list)");
        sites.extend(frontend("app", "const otherApi = { list: '/orders' }"));
        resolve(&mut sites);
        assert_eq!(sites.len(), 2);
    }

    #[test]
    fn ignore_ui_maps() {
        assert!(
            frontend(
                "app",
                "const menu = { home: '/home', icon: '/assets/x.svg' }"
            )
            .is_empty()
        );
    }

    #[test]
    fn local_urls_do_not_leak_between_functions() {
        let sites = frontend(
            "app",
            r#"
            function first() { const url = "/orders"; fetch(url); }
            function second(url) { fetch(url); }
        "#,
        );
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].route, "/orders");
    }

    #[test]
    fn prefer_exact_routes_and_constrain_gateway_prefixes() {
        let sites = frontend("a", "axios.get('/api/orders/v1/list?sort=1');");
        let call = &sites[0];
        assert_eq!(score(call, &implementation("POST", "/v1/list")), 0);
        assert_eq!(score(call, &implementation("GET", "/list")), 0);
        let wildcard = score(call, &implementation("GET", "/v1/{id}"));
        assert!(wildcard > 0);
        assert!(score(call, &implementation("GET", "/v1/list")) > wildcard);
    }
}
