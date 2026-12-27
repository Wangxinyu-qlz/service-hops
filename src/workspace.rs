// The editor pass scans only the current buffer. A click asks the project search
// service for candidate files (including unsaved documents) before reading them.
use crate::{Role, Site, Source, bridge, feign, http, mq, services::Services};
use openidea_plugin::{Error, Project, Task, TextQuery};
use std::collections::{BTreeSet, HashSet};

const JAVA: &[&str] = &["**/*.java"];
const FRONT: &[&str] = &[
    "**/*.vue", "**/*.js", "**/*.ts", "**/*.tsx", "**/*.jsx", "**/*.mjs",
];
const CONTRACTS: &str = r"@(?:[\w.]+\.)?(?:FeignClient|RestController|Controller|\w+Mapping)\b";

pub struct Workspace<'p> {
    project: &'p Project,
    services: Services<'p>,
    task: Option<&'p Task>,
    seen: HashSet<String>,
    pub incomplete: bool,
    bytes: usize,
}

impl<'p> Workspace<'p> {
    pub fn new(project: &'p Project, task: Option<&'p Task>) -> Result<Self, Error> {
        Ok(Self {
            project,
            services: Services::new(project, project.root()?),
            task,
            seen: HashSet::new(),
            incomplete: false,
            bytes: 0,
        })
    }

    fn progress(&self, message: &str) -> Result<(), Error> {
        if let Some(t) = self.task {
            if t.is_cancelled() {
                return Err(Error::Cancelled);
            }
            t.report(self.seen.len() as u32, None, Some(message));
        }
        Ok(())
    }

    fn load(
        &mut self,
        files: &mut Vec<Source>,
        pattern: &str,
        extensions: &[&str],
    ) -> Result<(), Error> {
        let query = TextQuery {
            pattern: pattern.into(),
            regex: true,
            case_sensitive: true,
            include: extensions.iter().map(|x| x.to_string()).collect(),
            exclude: [
                "**/node_modules/**",
                "**/target/**",
                "**/build/**",
                "**/dist/**",
                "**/*.min.js",
                "**/src/test/**",
                "**/tests/**",
                "**/.nuxt/**",
                "**/.output/**",
            ]
            .map(String::from)
            .into(),
            ..Default::default()
        };
        let results = self.project.search_text(&query, 10_000)?;
        self.incomplete |= results.limit_hit;
        let paths: BTreeSet<_> = results
            .matches
            .into_iter()
            .map(|m| m.location.path)
            .collect();
        for path in paths {
            if !self.seen.insert(path.clone()) {
                continue;
            }
            if self.seen.len().is_multiple_of(40) {
                self.progress("读取候选源码")?;
            }
            let text = match self.project.read_file(&path) {
                Ok(s) => s,
                Err(Error::NotFound(_)) => continue,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(_) => {
                    self.incomplete = true;
                    continue;
                }
            };
            // Leave room for parsing, the UI and Wasm bindgen inside the 256 MiB store.
            if text.len() > 2 * 1024 * 1024 || self.bytes + text.len() > 48 * 1024 * 1024 {
                self.incomplete = true;
                continue;
            }
            self.bytes += text.len();
            let service = self.services.name(&path);
            files.push(Source {
                path,
                service,
                text,
            });
        }
        Ok(())
    }

    pub fn collect(&mut self, path: &str, line: u32, roles: &[Role]) -> Result<Vec<Site>, Error> {
        let current = Source {
            path: path.into(),
            service: self.services.name(path),
            text: self.project.read_file(path)?,
        };
        self.seen.insert(path.into());
        let mut files = vec![current];
        let mut sites = Vec::new();
        let has = |r| roles.contains(&r);
        if has(Role::Consumer) || has(Role::Producer) {
            self.progress("查找 RocketMQ 生产者和消费者")?;
            self.load(&mut files, mq::SEARCH, JAVA)?;
            for src in &files {
                sites.extend(mq::scan(src));
            }
            mq::resolve(&mut sites, &files);
        }
        if roles
            .iter()
            .all(|r| matches!(r, Role::Producer | Role::Consumer))
        {
            return Ok(sites);
        }
        self.progress("匹配服务接口和实现")?;
        if self.task.is_none() && has(Role::Implementation) {
            // Definition from an implementation only needs clients of this controller.
            self.load(&mut files, r"@(?:[\w.]+\.)?FeignClient\b", JAVA)?;
            if files[0].text.contains("implements")
                || files[1..].iter().any(|f| f.text.contains("extends"))
            {
                self.load(&mut files, CONTRACTS, JAVA)?;
            }
        } else {
            self.load(&mut files, CONTRACTS, JAVA)?;
        }
        feign::resolve(&mut sites, &files);
        if has(Role::Declaration) || has(Role::Implementation) {
            let endpoints: Vec<_> = sites
                .iter()
                .filter(|s| s.path == path && s.line == line)
                .collect();
            // A client type need not end in "Client". Only search for the types actually
            // declared in this workspace. The Java pass verifies package imports and arity.
            let names: BTreeSet<_> = sites
                .iter()
                .filter(|s| {
                    s.role == Role::Declaration
                        && endpoints
                            .iter()
                            .any(|origin| *origin == *s || feign::matches(origin, s))
                })
                .filter_map(|s| s.key.split_once('#')?.0.rsplit('.').next())
                .map(regex::escape)
                .collect();
            if !names.is_empty() {
                self.progress("查找 Feign 调用方")?;
                let before = files.len();
                let pattern = format!(
                    r"\b(?:{})\b",
                    names.into_iter().collect::<Vec<_>>().join("|")
                );
                self.load(&mut files, &pattern, JAVA)?;
                let calls: Vec<_> = files[before..]
                    .iter()
                    .flat_map(|file| feign::scan_calls(file, &sites))
                    .collect();
                sites.extend(calls);
            }
        }
        // Native definition requests have a tighter latency budget. Only Feign
        // and MQ use that provider; the gutter also offers reverse HTTP lookup.
        if self.task.is_some() && (has(Role::Http) || has(Role::Implementation)) {
            self.http(&mut files, &mut sites, line, has(Role::Implementation))?;
        }
        self.progress("整理跳转位置")?;
        Ok(sites)
    }

    fn http(
        &mut self,
        files: &mut Vec<Source>,
        sites: &mut Vec<Site>,
        line: u32,
        reverse: bool,
    ) -> Result<(), Error> {
        self.progress("关联前端请求和服务路由")?;
        self.load(
            files,
            r"@\w+\.(get|post|put|patch|delete)\s*\(",
            &["**/*.py"],
        )?;
        for file in files.iter().filter(|f| f.path.ends_with(".py")) {
            sites.extend(bridge::scan(file));
        }
        let origin = &files[0];
        if reverse {
            // First find the route and API tables, then look for uses of their keys.
            // For a purely dynamic mapping there is no segment to filter on.
            let routes: Option<BTreeSet<_>> = sites
                .iter()
                .filter(|s| {
                    s.role == Role::Implementation && s.path == origin.path && s.line == line
                })
                .map(|s| {
                    s.route
                        .split('/')
                        .filter(|p| !p.is_empty() && !p.contains(['{', '*']))
                        .max_by_key(|p| p.len())
                        .map(regex::escape)
                })
                .collect();
            let mut extensions = FRONT.to_vec();
            extensions.extend_from_slice(JAVA);
            if let Some(routes) = routes.filter(|r| !r.is_empty()) {
                self.load(
                    files,
                    &routes.into_iter().collect::<Vec<_>>().join("|"),
                    &extensions,
                )?;
            } else {
                self.load(files, http::SEARCH, FRONT)?;
                self.load(files, bridge::SEARCH, JAVA)?;
            }
            // Some clients were already loaded as controllers or Feign callers.
            // Scan those too, without re-reading them.
            self.requests(files, sites)?;
            let keys: BTreeSet<_> = sites
                .iter()
                .filter_map(|s| {
                    let key = s.key.strip_prefix("def:")?;
                    sites
                        .iter()
                        .any(|e| {
                            e.role == Role::Implementation
                                && e.path == files[0].path
                                && e.line == line
                                && http::score(s, e) > 0
                        })
                        .then(|| regex::escape(key.strip_prefix("java:").unwrap_or(key)))
                })
                .collect();
            if !keys.is_empty() {
                let start = files.len();
                self.load(
                    files,
                    &keys.into_iter().collect::<Vec<_>>().join("|"),
                    &extensions,
                )?;
                self.requests(&files[start..], sites)?;
            }
        } else {
            // A literal URL needs no other client-side sources at all.
            self.requests(&files[..1], sites)?;
            let frontend = is_frontend(&origin.path);
            let keys: BTreeSet<_> = sites
                .iter()
                .filter(|s| {
                    s.role == Role::Http
                        && s.line == line
                        && !s.key.is_empty()
                        && !s.key.starts_with("def:")
                })
                .map(|s| regex::escape(s.key.rsplit('.').next().unwrap()))
                .collect();
            if !keys.is_empty() {
                let pattern = format!(
                    r"(?:{})\s*[:=]",
                    keys.into_iter().collect::<Vec<_>>().join("|")
                );
                self.load(files, &pattern, if frontend { FRONT } else { JAVA })?;
                self.requests(&files[1..], sites)?;
            }
        }
        http::resolve(sites);
        Ok(())
    }

    fn requests(&self, files: &[Source], sites: &mut Vec<Site>) -> Result<(), Error> {
        for (i, file) in files.iter().enumerate() {
            if i.is_multiple_of(40) {
                self.progress("解析 HTTP 请求")?;
            }
            if is_frontend(&file.path) {
                sites.extend(http::scan(file));
            } else if file.path.ends_with(".java") {
                sites.extend(bridge::scan(file));
            }
        }
        Ok(())
    }
}

pub fn is_frontend(path: &str) -> bool {
    FRONT.iter().any(|glob| path.ends_with(&glob[4..]))
}
