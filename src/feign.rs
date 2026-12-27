//! Static Java navigation. The HTTP identity follows archviz-tool's
//! EnhancementScanner: service, HTTP verb and normalized controller path.
//! The Java identity stays separate: package-qualified client, method and arity.
use crate::{Role, Site, Source};
use std::collections::HashMap;

fn ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$') || b >= 128
}

// Borrow tokens from the source so every method and call has its exact byte offset.
// Quoted tokens stay atomic (including commas and braces); comments are discarded.
fn lex(text: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        match &bytes[i..] {
            [b'/', b'/', ..] => {
                i += text[i..].find('\n').unwrap_or(bytes.len() - i);
                continue;
            }
            [b'/', b'*', ..] => {
                i += 2;
                i += text[i..].find("*/").map_or(bytes.len() - i, |n| n + 2);
                continue;
            }
            [b'"', b'"', b'"', ..] => {
                i += 3;
                i += text[i..].find("\"\"\"").map_or(bytes.len() - i, |n| n + 3);
            }
            [q @ (b'"' | b'\''), ..] => {
                i += 1;
                while i < bytes.len() {
                    let ch = bytes[i];
                    i += 1;
                    if ch == *q || ch == b'\n' {
                        break;
                    }
                    if ch == b'\\' && i < bytes.len() {
                        i += 1;
                    }
                }
            }
            [b, ..] if b.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            [b, ..] if ident(*b) => {
                while i < bytes.len() && ident(bytes[i]) {
                    i += 1;
                }
            }
            _ => i += 1,
        }
        result.push(&text[start..i]);
    }
    result
}

fn offset(src: &Source, token: &str) -> usize {
    token.as_ptr() as usize - src.text.as_ptr() as usize
}

fn close(ts: &[&str], start: usize, end: &str) -> usize {
    let mut depth = 0;
    for (i, token) in ts.iter().enumerate().skip(start) {
        if *token == ts[start] {
            depth += 1;
        }
        if *token == end {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
    }
    ts.len()
}

fn args<'a>(ts: &'a [&'a str]) -> Vec<&'a [&'a str]> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut depth = 0;
    for (i, token) in ts.iter().enumerate() {
        match *token {
            "(" | "[" | "{" | "<" => depth += 1,
            ")" | "]" | "}" | ">" if depth > 0 => depth -= 1,
            "," if depth == 0 => {
                result.push(&ts[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < ts.len() {
        result.push(&ts[start..]);
    }
    result
}

#[derive(Default)]
struct Names {
    package: String,
    imports: HashMap<String, String>,
    stars: Vec<String>,
}

impl Names {
    fn parse(ts: &[&str]) -> Self {
        let mut names = Names::default();
        for (i, t) in ts.iter().enumerate() {
            match *t {
                "class" | "interface" | "{" => break,
                "package" | "import" => {
                    let name: String = ts[i + 1..]
                        .iter()
                        .take_while(|s| **s != ";")
                        .copied()
                        .collect();
                    if *t == "package" {
                        names.package = name;
                    } else if let Some(prefix) = name.strip_suffix(".*") {
                        names.stars.push(prefix.to_owned());
                    } else if let Some((_, simple)) = name.rsplit_once('.') {
                        names.imports.insert(simple.to_owned(), name);
                    }
                }
                _ => {}
            }
        }
        names
    }

    fn qualify(&self, name: &str) -> String {
        if let Some(full) = self.imports.get(name) {
            full.clone()
        } else if self.package.is_empty() || name.contains('.') {
            name.into()
        } else {
            format!("{}.{name}", self.package)
        }
    }
}

struct Annotation<'a> {
    name: &'a str,
    args: Vec<&'a [&'a str]>,
}

impl<'a> Annotation<'a> {
    fn parse(ts: &'a [&'a str], i: &mut usize) -> Self {
        *i += 1;
        while ts.get(*i + 1) == Some(&".") && *i + 2 < ts.len() {
            *i += 2;
        }
        let name = ts.get(*i).copied().unwrap_or("");
        *i += 1;
        let mut params = vec![];
        if ts.get(*i) == Some(&"(") {
            let end = close(ts, *i, ")");
            params = args(&ts[*i + 1..end]);
            *i = end + 1;
        }
        Self { name, args: params }
    }

    fn attr(&self, names: &[&str]) -> Option<&'a [&'a str]> {
        self.args.iter().find_map(|arg| match arg {
            [name, "=", value @ ..] => names.contains(name).then_some(value),
            _ => names.contains(&"").then_some(*arg),
        })
    }

    fn paths(&self, names: &[&str]) -> Vec<String> {
        let Some(arg) = self.attr(names) else {
            return vec![String::new()];
        };
        let values = match arg {
            ["{", values @ .., "}"] => args(values),
            _ => vec![arg],
        };
        values
            .into_iter()
            .filter_map(|value| {
                let mut path = String::new();
                for token in value {
                    if *token != "+" {
                        path.push_str(token.strip_prefix('"')?.strip_suffix('"')?);
                    }
                }
                Some(path)
            })
            .collect()
    }

    fn verbs(&self) -> Vec<&str> {
        match self.name {
            "GetMapping" => vec!["GET"],
            "PostMapping" => vec!["POST"],
            "PutMapping" => vec!["PUT"],
            "DeleteMapping" => vec!["DELETE"],
            "PatchMapping" => vec!["PATCH"],
            _ => self.attr(&["method"]).map_or_else(
                || vec![""],
                |values| {
                    values
                        .iter()
                        .copied()
                        .filter(|v| {
                            matches!(
                                *v,
                                "GET"
                                    | "POST"
                                    | "PUT"
                                    | "DELETE"
                                    | "PATCH"
                                    | "HEAD"
                                    | "OPTIONS"
                                    | "TRACE"
                            )
                        })
                        .collect()
                },
            ),
        }
    }
}

fn join(base: &str, path: &str) -> String {
    let segments = base
        .split('/')
        .chain(path.split('/'))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    format!("/{}", segments.join("/"))
}

struct Contract {
    name: String,
    parents: Vec<String>,
    client: Option<String>,
    bases: Vec<String>,
    controller: bool,
    methods: Vec<Site>,
    overrides: Vec<String>,
}

impl Contract {
    fn methods(&mut self, src: &Source, ts: &[&str]) {
        let mut i = 0;
        let mut mapping = None;
        let mut field = false;
        let mut annotated_override = false;
        while i < ts.len() {
            match ts[i] {
                "@" => {
                    let ann = Annotation::parse(ts, &mut i);
                    annotated_override |= ann.name == "Override";
                    if ann.name.ends_with("Mapping") {
                        mapping = Some(ann);
                    }
                    continue;
                }
                "{" => {
                    i = close(ts, i, "}");
                    mapping = None;
                    annotated_override = false;
                    field = false;
                }
                ";" => {
                    mapping = None;
                    annotated_override = false;
                    field = false;
                }
                "=" => field = true,
                "(" if i > 0 && !field => {
                    let name = ts[i - 1];
                    let end = close(ts, i, ")");
                    let arity = args(&ts[i + 1..end]).len();
                    i = end;
                    let role = if self.controller {
                        Role::Implementation
                    } else {
                        Role::Declaration
                    };
                    let label = format!("{}.{}", simple(&self.name), name);
                    let mut site = src.site(offset(src, name), role, label);
                    site.key = format!("{}#{name}/{arity}", self.name);
                    if let Some(ann) = mapping.take() {
                        for path in ann.paths(&["path", "value", ""]) {
                            for verb in ann.verbs() {
                                for base in &self.bases {
                                    site.verb = verb.into();
                                    site.route = join(base, &path);
                                    site.target = self.client.clone().unwrap_or_default();
                                    self.methods.push(site.clone());
                                }
                            }
                        }
                    } else if self.controller && !self.parents.is_empty() {
                        // May inherit the mapping from a shared API.
                        if annotated_override {
                            self.overrides.push(site.key.clone());
                        }
                        self.methods.push(site);
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

fn simple(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

fn contracts(src: &Source, ts: &[&str], names: &Names) -> Vec<Contract> {
    let mut types = vec![];
    let mut annotations = vec![];
    let mut i = 0;
    while i < ts.len() {
        match ts[i] {
            "@" if ts.get(i + 1) != Some(&"interface") => {
                annotations.push(Annotation::parse(ts, &mut i));
                continue;
            }
            "interface" | "class" if i + 1 < ts.len() => {
                let Some(n) = ts[i + 2..].iter().position(|s| *s == "{") else {
                    break;
                };
                let open = i + 2 + n;
                let end = close(ts, open, "}");
                let controller = annotations
                    .iter()
                    .any(|a| matches!(a.name, "RestController" | "Controller"));
                if ts[i] == "interface" || controller {
                    let head = &ts[i + 2..open];
                    let parents = head
                        .iter()
                        .position(|s| matches!(*s, "extends" | "implements"))
                        .map(|k| {
                            args(&head[k + 1..])
                                .iter()
                                .map(|part| {
                                    let parent: String =
                                        part.iter().take_while(|s| **s != "<").copied().collect();
                                    names.qualify(&parent)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let client = annotations.iter().find(|a| a.name == "FeignClient");
                    let target = client.map(|a| {
                        let name = a
                            .paths(&["name", "value", "serviceId", ""])
                            .pop()
                            .unwrap_or_default();
                        if name.starts_with("${") {
                            name.trim_end_matches('}')
                                .split_once(':')
                                .map(|(_, default)| default.to_owned())
                                .unwrap_or_default()
                        } else {
                            name
                        }
                    });
                    let bases = if let Some(a) = client.filter(|a| a.attr(&["path"]).is_some()) {
                        a.paths(&["path"])
                    } else if let Some(a) = annotations.iter().find(|a| a.name == "RequestMapping")
                    {
                        a.paths(&["value", "path", ""])
                    } else {
                        vec![String::new()]
                    };
                    let mut contract = Contract {
                        name: names.qualify(ts[i + 1]),
                        parents,
                        client: target,
                        bases,
                        controller,
                        methods: vec![],
                        overrides: vec![],
                    };
                    contract.methods(src, &ts[open + 1..end]);
                    types.push(contract);
                }
                annotations.clear();
                i = end;
            }
            ";" => annotations.clear(),
            _ => {}
        }
        i += 1;
    }
    types
}

fn endpoints(types: &[Contract]) -> Vec<Site> {
    let mut out = Vec::new();
    for child in types.iter().filter(|t| t.controller || t.client.is_some()) {
        out.extend(
            child
                .methods
                .iter()
                .filter(|m| !m.route.is_empty())
                .cloned(),
        );
        for parent in types.iter().filter(|p| child.parents.contains(&p.name)) {
            for inherited in parent.methods.iter().filter(|m| !m.route.is_empty()) {
                let Some((_, suffix)) = inherited.key.split_once('#') else {
                    continue;
                };
                let key = format!("{}#{suffix}", child.name);
                let own = child.methods.iter().find(|s| s.key == key);
                if own.is_some_and(|s| !s.route.is_empty()) {
                    continue;
                }
                for base in &child.bases {
                    let mut site = if let Some(method) = own {
                        method.clone()
                    } else if let Some(service) = &child.client {
                        let mut site = inherited.clone();
                        site.key = key.clone();
                        site.target = service.clone();
                        site
                    } else {
                        continue;
                    };
                    site.route = join(base, &inherited.route);
                    site.verb.clone_from(&inherited.verb);
                    out.push(site);
                }
            }
        }
    }
    out
}

fn api_type(name: &str) -> bool {
    name.contains("Feign") || ["Client", "Api", "API"].iter().any(|s| name.ends_with(s))
}

fn calls(
    src: &Source,
    ts: &[&str],
    names: &Names,
    declarations: Option<&[Site]>,
    mut candidate: impl FnMut(&str) -> bool,
) -> Vec<Site> {
    let mut clients = HashMap::<&str, Vec<&str>>::new();
    let mut methods = HashMap::<&str, Vec<&Site>>::new();
    for decl in declarations
        .unwrap_or_default()
        .iter()
        .filter(|s| s.role == Role::Declaration)
    {
        if let Some((class, _)) = decl.key.split_once('#') {
            let class_names = clients.entry(simple(class)).or_default();
            if !class_names.contains(&class) {
                class_names.push(class);
            }
            methods.entry(&decl.key).or_default().push(decl);
        }
    }
    let mut bindings = HashMap::new();
    for (i, pair) in ts.windows(2).enumerate() {
        let (name, variable) = (pair[0], pair[1]);
        if !ident(variable.as_bytes()[0]) || !name.starts_with(char::is_uppercase) {
            continue;
        }
        let known = clients.get(name);
        if declarations.is_some() && known.is_none() {
            continue;
        }
        let mut start = i;
        while start >= 2 && ts[start - 1] == "." && ident(ts[start - 2].as_bytes()[0]) {
            start -= 2;
        }
        let mut ty = names.qualify(&ts[start..=i].concat());
        if let Some(known) = known
            && !known.contains(&ty.as_str())
        {
            if start != i || names.imports.contains_key(name) {
                continue;
            }
            let mut candidates = known.iter().filter(|full| {
                full.rsplit_once('.')
                    .is_some_and(|(pkg, _)| names.stars.iter().any(|p| p == pkg))
            });
            if let Some(first) = candidates.next()
                && candidates.next().is_none()
            {
                ty = (*first).to_owned();
            } else if known.len() == 1 && names.package.is_empty() {
                ty = known[0].to_owned();
            } else {
                continue;
            }
        }
        bindings.insert(variable, ty);
    }
    let mut out = Vec::new();
    if bindings.is_empty() {
        return out;
    }
    for (i, tokens) in ts.windows(4).enumerate() {
        let [receiver, ".", method, "("] = tokens else {
            continue;
        };
        let Some(ty) = bindings.get(receiver) else {
            continue;
        };
        if declarations.is_none() && !candidate(simple(ty)) {
            continue;
        }
        let end = close(ts, i + 3, ")");
        if end == ts.len() {
            continue;
        }
        let arity = args(&ts[i + 4..end]).len();
        let key = format!("{ty}#{method}/{arity}");
        let label = format!("{receiver}.{method}");
        if declarations.is_some() && !methods.contains_key(key.as_str()) {
            continue;
        }
        let mut site = src.site(offset(src, method), Role::Caller, label);
        site.key = key;
        if let Some(decls) = methods.get(site.key.as_str()) {
            for decl in decls {
                site.verb.clone_from(&decl.verb);
                site.route.clone_from(&decl.route);
                site.target.clone_from(&decl.target);
                out.push(site.clone());
            }
        } else {
            out.push(site);
        }
    }
    out
}

/// Fast editor pass, before project-wide declarations are available.
#[cfg(test)]
pub fn scan(src: &Source) -> Vec<Site> {
    scan_editor(src, |_| None)
}

pub fn scan_editor(src: &Source, mut is_feign: impl FnMut(&str) -> Option<bool>) -> Vec<Site> {
    if !src.path.ends_with(".java") {
        return vec![];
    }
    let ts = lex(&src.text);
    let names = Names::parse(&ts);
    let types = contracts(src, &ts, &names);
    let mut out = endpoints(&types);
    // A shared interface can carry all mappings; the client/implementation can
    // be in another file. Only expose possible overrides in the fast pass.
    for ty in &types {
        if !ty.controller && ty.client.is_none() {
            out.extend(ty.methods.iter().cloned());
        } else if ty.controller && ty.parents.iter().any(|p| api_type(simple(p))) {
            for method in &ty.methods {
                if ty.overrides.contains(&method.key) && !out.iter().any(|s| s.key == method.key) {
                    out.push(method.clone());
                }
            }
        }
    }
    let mut checked = HashMap::new();
    out.extend(calls(src, &ts, &names, None, |name| {
        *checked
            .entry(name.to_owned())
            .or_insert_with(|| is_feign(name).unwrap_or_else(|| api_type(name)))
    }));
    out
}

/// Resolve typed receivers using only the Feign contracts found in the workspace.
pub fn scan_calls(src: &Source, declarations: &[Site]) -> Vec<Site> {
    if !src.path.ends_with(".java") {
        return vec![];
    }
    let ts = lex(&src.text);
    calls(src, &ts, &Names::parse(&ts), Some(declarations), |_| false)
}

pub fn resolve(sites: &mut Vec<Site>, files: &[Source]) {
    let mut types = Vec::new();
    for src in files.iter().filter(|s| {
        s.path.ends_with(".java")
            && (s.text.contains("Mapping")
                || s.text.contains("Controller")
                || s.text.contains("FeignClient"))
    }) {
        let ts = lex(&src.text);
        types.extend(contracts(src, &ts, &Names::parse(&ts)));
    }
    let mut routes = endpoints(&types);
    let declarations: Vec<_> = routes
        .iter()
        .filter(|s| s.role == Role::Declaration)
        .cloned()
        .collect();
    if !declarations.is_empty() {
        for file in files {
            routes.extend(scan_calls(file, &declarations));
        }
    }
    sites.retain(|s| {
        !matches!(
            s.role,
            Role::Caller | Role::Declaration | Role::Implementation
        )
    });
    sites.extend(routes);
}

fn canonical<'a>(path: &'a str, service: &'a str) -> impl Iterator<Item = &'a str> {
    let mut parts = path.split('/').filter(|s| !s.is_empty()).peekable();
    if !service.is_empty() && parts.peek() == Some(&service) {
        parts.next();
    }
    parts.map(|p| {
        if p.starts_with('{') && p.ends_with('}') {
            "{}"
        } else {
            p
        }
    })
}

pub fn matches(a: &Site, b: &Site) -> bool {
    match (a.role, b.role) {
        (Role::Declaration, Role::Caller) | (Role::Caller, Role::Declaration) => {
            a.key == b.key
                && (a.route.is_empty()
                    || b.route.is_empty()
                    || (a.route == b.route && a.target == b.target && a.verb == b.verb))
        }
        (Role::Implementation, Role::Declaration | Role::Caller) => matches(b, a),
        (Role::Declaration | Role::Caller, Role::Implementation) => {
            !a.route.is_empty()
                && !b.route.is_empty()
                && (a.target.is_empty() || a.target == b.service)
                && (a.verb.is_empty() || b.verb.is_empty() || a.verb == b.verb)
                && canonical(&a.route, &a.target).eq(canonical(&b.route, &b.service))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(service: &str, text: &str) -> Source {
        Source {
            service: service.into(),
            path: format!("projects/{service}/Demo.java"),
            text: text.into(),
        }
    }

    fn project(files: &[Source]) -> Vec<Site> {
        let mut sites = files.iter().flat_map(scan).collect();
        resolve(&mut sites, files);
        sites
    }

    #[test]
    fn three_way_navigation_disambiguates_service_import_verb_and_arity() {
        let sites = project(&[
            src(
                "web",
                r#"package web;
                import shared.QualityClient;
                class Job {
                    private final QualityClient audit;
                    void start() {
                        // audit.submit("test", 1);
                        log.info("audit.submit(1,2)");
                        /* audit.submit(1,2); */ this.audit
                            .submit(lookup(1, 2), "a,b");
                    }
                }"#,
            ),
            src(
                "other",
                r#"package hidden;
                @FeignClient("other") interface QualityClient {
                    @PostMapping("/api/{id}") void submit(String id, String data);
                }"#,
            ),
            src(
                "common",
                r#"package shared;
                @FeignClient(contextId = "quality-upload", value = "quality")
                interface QualityClient {
                    @PostMapping(value = "quality//api/{id}/")
                    void submit(@PathVariable String id, @RequestBody Map<String, String> data);
                    @PostMapping("quality/alternative")
                    void submit(String id);
                }"#,
            ),
            src(
                "quality",
                r#"@RestController @RequestMapping("/api/")
                class Inspection {
                    @GetMapping("{jobId}") void read() {}
                    @RequestMapping(path = "/{jobId}", method = RequestMethod.POST)
                    public Response run(int n) {}
                }"#,
            ),
            src(
                "other",
                r#"@Controller class Another {
                @PostMapping("/api/{jobId}") void send() {}
            }"#,
            ),
        ]);
        let calls: Vec<_> = sites.iter().filter(|s| s.role == Role::Caller).collect();
        assert_eq!(calls.len(), 1);
        let call = calls[0];
        assert_eq!((call.line, call.column, call.end), (8, 29, 35));
        assert_eq!(call.key, "shared.QualityClient#submit/2");
        let targets: Vec<_> = sites.iter().filter(|s| matches(call, s)).collect();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].label, "QualityClient.submit");
        assert_eq!(targets[1].label, "Inspection.run");
        for a in [call, targets[0], targets[1]] {
            for b in [call, targets[0], targets[1]] {
                assert_eq!(matches(a, b), a.role != b.role);
            }
        }
    }

    #[test]
    fn interface_mapping_is_inherited_by_both_sides() {
        let api = src(
            "common",
            r#"package contracts;
            @RequestMapping("/v1") interface ScanApi {
                @GetMapping("/state") Status state();
            }"#,
        );
        let client = src(
            "api",
            r#"package device; import contracts.ScanApi;
            @FeignClient(name = "${remote:scanner}", path = "/scanner")
            interface Driver extends ScanApi {}"#,
        );
        let controller = src(
            "scanner",
            r#"package server; import contracts.ScanApi;
            @RestController class DriverController implements ScanApi {
                @Override public Status state() { return OK; }
            }"#,
        );
        let caller = src(
            "app",
            "package app; import device.*; class X { void run(Driver d) { d.state(); } }",
        );
        assert_eq!(scan(&api)[0].role, Role::Declaration);
        assert_eq!(scan(&controller)[0].role, Role::Implementation);
        let sites = project(&[api, client, controller, caller]);
        assert_eq!(sites.len(), 3);
        assert!(
            sites
                .iter()
                .all(|a| sites.iter().filter(|b| matches(a, b)).count() == 2)
        );
        assert_eq!(sites[0].key, "device.Driver#state/0");
        assert_eq!(sites[0].route, "/scanner/v1/state");
        assert_eq!(sites[0].service, "common");
    }

    #[test]
    fn controller_implements_client_without_repeating_mapping() {
        let file = src(
            "billing",
            r#"
            @FeignClient("billing") @RequestMapping("/pay")
            interface BillingClient { @PostMapping void charge(Payment payment); }
            @RestController class Pay implements BillingClient {
                @Override public void charge(Payment payment) {}
            }
            class Fallback implements BillingClient { public void charge(Payment payment) {} }
        "#,
        );
        let sites = scan(&file);
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[1].route, "/pay");
        assert!(matches(&sites[0], &sites[1]));
    }

    #[test]
    fn mappings_support_arrays_and_do_not_invent_unknown_paths() {
        let file = src(
            "edge",
            r#"
            @org.springframework.cloud.openfeign.FeignClient(name="stream", path="/v1")
            interface Edge {
                @RequestMapping(value = {"/A", "B"}, method = {GET, RequestMethod.POST})
                String find();
                @RequestMapping(path = Constants.UNKNOWN) Object unknown();
            }"#,
        );
        let sites = scan(&file);
        assert_eq!(sites.len(), 4);
        assert!(sites.iter().any(|s| s.route == "/v1/A" && s.verb == "GET"));
        assert!(sites.iter().any(|s| s.route == "/v1/B" && s.verb == "POST"));
    }

    #[test]
    fn unrelated_clients_and_strings_are_removed_when_resolved() {
        let sites = project(&[
            src(
                "billing",
                r#"package corp; @FeignClient("billing") interface BillingClient {
                @GetMapping("/invoice") void load();
            }"#,
            ),
            src(
                "ui",
                r#"package ui; import another.BillingClient;
                class X {
                    BillingClient b;
                    String s = "b.load(); @FeignClient(\"x\")";
                    void run() { b.load(); }
                }"#,
            ),
        ]);
        assert_eq!(sites.len(), 1);
    }
}
