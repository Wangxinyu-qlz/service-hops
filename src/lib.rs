mod bridge;
mod feign;
mod http;
mod model;
mod mq;
mod services;
mod workspace;

pub use model::*;
use openidea_plugin::{
    Error, Invocation, Location, NotificationLevel, PickItem, Plugin, Position, Project, Range,
    host,
    language_features::{Document, GutterAction, LanguageFeatures},
    providers::Providers,
    register_plugin,
};
use services::basename;
use std::collections::BTreeMap;
use workspace::{Workspace, is_frontend};

#[derive(Default)]
struct ServiceHops;
register_plugin!(ServiceHops, language_features, providers);

impl Role {
    fn title(self) -> &'static str {
        match self {
            Self::Caller => "Feign 调用",
            Self::Declaration => "Feign 声明",
            Self::Implementation => "服务实现",
            Self::Http => "HTTP 请求",
            Self::Producer => "MQ 生产者",
            Self::Consumer => "MQ 消费者",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Producer | Self::Consumer => "icons/rocketmq.svg",
            Self::Declaration | Self::Caller => "icons/feign.svg",
            Self::Implementation | Self::Http => "icons/http.svg",
        }
    }
}

fn current(src: &Source) -> Vec<Site> {
    if is_frontend(&src.path) {
        return http::scan(src);
    }
    let started = std::time::Instant::now();
    let project = host::invoking_project().or_else(|| host::project_of(&src.path));
    let mut sites = feign::scan_editor(src, |name| {
        // The host's in-memory symbol index lets us recognize arbitrary client
        // names without searching the workspace on the editor's typing path.
        // The host drops a gutter answer at 50 ms. Leave time for MQ and
        // HTTP markers in large files and fall back to naming conventions.
        if started.elapsed().as_millis() >= 12
            || host::call_budget().answer_ms.is_some_and(|ms| ms < 25)
        {
            return None;
        }
        let project = project.as_ref()?;
        let mut resolved = None;
        for symbol in project.symbols(name, 16).ok()? {
            if symbol.name != name
                || !symbol.location.path.ends_with(".java")
                || !matches!(symbol.kind.as_str(), "interface" | "class")
            {
                continue;
            }
            if symbol.kind == "interface"
                && project
                    .read_file(&symbol.location.path)
                    .ok()?
                    .contains("FeignClient")
            {
                return Some(true);
            }
            resolved = Some(false);
        }
        resolved
    });
    sites.extend(mq::scan(src));
    sites.extend(bridge::scan(src));
    sites
}

fn local(path: &str, text: &str) -> Vec<Site> {
    current(&Source {
        path: path.into(),
        service: String::new(),
        text: text.into(),
    })
}

impl LanguageFeatures for ServiceHops {
    fn gutter_actions(&mut self, doc: &Document) -> Vec<GutterAction> {
        let mut lines = BTreeMap::new();
        for s in local(&doc.path, &doc.text) {
            // Multi-route mappings at the same identifier share a single button.
            lines
                .entry((s.line, s.role.icon()))
                .or_insert_with(|| GutterAction {
                    line: s.line,
                    icon: Some(s.role.icon().into()),
                    tooltip: format!("{} · {}\n按服务查看关联位置", s.role.title(), s.label),
                    command: "jump".into(),
                    argument: serde_json::to_string(&(&doc.path, s.line, s.role)).ok(),
                });
        }
        lines.into_values().collect()
    }
}

fn related(origin: &Site, candidate: &Site, all: &[Site]) -> bool {
    let (call, endpoint) = match (origin.role, candidate.role) {
        (Role::Producer, Role::Consumer) | (Role::Consumer, Role::Producer) => {
            return mq::matches(origin, candidate);
        }
        (Role::Http, Role::Implementation) => (origin, candidate),
        (Role::Implementation, Role::Http) => (candidate, origin),
        _ => return feign::matches(origin, candidate),
    };
    let score = http::score(call, endpoint);
    score > 0
        && !all
            .iter()
            .any(|s| s.role == Role::Implementation && http::score(call, s) > score)
}

fn targets<'a>(
    sites: &'a [Site],
    path: &str,
    line: u32,
    role: Option<Role>,
    column: Option<u32>,
) -> Vec<&'a Site> {
    let mut results = Vec::new();
    for origin in sites.iter().filter(|s| {
        s.path == path
            && s.line == line
            && role.is_none_or(|r| r.icon() == s.role.icon())
            && column.is_none_or(|c| s.column <= c && c < s.end)
    }) {
        results.extend(sites.iter().filter(|s| related(origin, s, sites)));
    }
    results.sort_by_key(|s| (&s.service, s.role, &s.path, s.line, s.column));
    results.dedup_by_key(|s| (&s.path, s.line, s.column, s.role));
    results
}

fn lookup(
    project: &Project,
    path: &str,
    line: u32,
    role: Option<Role>,
    column: Option<u32>,
    task: Option<&openidea_plugin::Task>,
) -> Result<(Vec<Site>, bool), Error> {
    let mut roles = if let Some(r) = role {
        vec![r]
    } else {
        local(path, &project.read_file(path)?)
            .into_iter()
            .filter(|s| s.line == line)
            .map(|s| s.role)
            .collect()
    };
    if roles.is_empty() && path.ends_with(".java") {
        // The explicit command also resolves clients without a conventional type suffix.
        roles.push(Role::Caller);
    }
    if roles.is_empty() {
        return Ok((Vec::new(), false));
    }
    let mut workspace = Workspace::new(project, task)?;
    let sites = workspace.collect(path, line, &roles)?;
    let found = targets(&sites, path, line, role, column)
        .into_iter()
        .cloned()
        .collect();
    Ok((found, workspace.incomplete))
}

impl Providers for ServiceHops {
    fn definition(&mut self, doc: &Document, at: Position) -> Vec<Location> {
        if !doc.path.ends_with(".java") {
            return Vec::new();
        }
        // Only contribute on matched identifiers. All other navigation belongs to the LSP.
        let Some(site) = local(&doc.path, &doc.text).into_iter().find(|s| {
            s.line == at.line
                && s.column <= at.character
                && at.character < s.end
                && s.role != Role::Http
        }) else {
            return Vec::new();
        };
        let Some(project) = host::project_of(&doc.path) else {
            return Vec::new();
        };
        let Ok((found, _)) = lookup(
            &project,
            &doc.path,
            at.line,
            Some(site.role),
            Some(at.character),
            None,
        ) else {
            return Vec::new();
        };
        found
            .into_iter()
            .map(|s| Location {
                path: s.path,
                range: Range::new(
                    Position::new(s.line, s.column),
                    Position::new(s.line, s.end),
                ),
            })
            .collect()
    }
}

fn item(i: usize, s: &Site) -> PickItem {
    let role = if s.role == Role::Http && s.key.starts_with("def:") {
        "接口地址"
    } else {
        s.role.title()
    };
    let detail = match s.role {
        Role::Producer | Role::Consumer => format!("{} {}", s.key, s.tag),
        Role::Http => String::new(),
        _ => format!("{} {}", s.verb, s.route),
    };
    PickItem::new(
        &i.to_string(),
        &format!("{}  ›  {role}  ·  {}", s.service, s.label),
    )
    .description(&format!(
        "{}:{}   {}",
        basename(&s.path),
        s.line + 1,
        detail.trim()
    ))
}

impl Plugin for ServiceHops {
    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        if id != "jump" {
            return Err(Error::Invalid(id.into()));
        }
        let project = ctx.project().ok_or("请先打开工程目录")?;
        let (path, line, role) = if let Some(raw) = arg {
            let (path, line, role): (String, u32, Role) =
                serde_json::from_str(raw).map_err(|_| Error::Invalid("无法读取行首位置".into()))?;
            (path, line, Some(role))
        } else {
            let editor = ctx.editor().ok_or("请先打开源码文件")?;
            (
                editor.path(),
                editor
                    .selections()?
                    .first()
                    .ok_or("请将光标放在端点或调用行")?
                    .start
                    .line,
                None,
            )
        };
        let task = host::begin_task("Service Hops · 查找关联位置", true);
        let (found, partial) = lookup(&project, &path, line, role, None, Some(&task))?;
        drop(task);
        if partial {
            host::notify(
                NotificationLevel::Warning,
                "Service Hops",
                "部分文件无法读取或搜索结果达到上限，列表可能不完整。",
            );
        }
        if found.is_empty() {
            return Ok(Some("当前工作空间中未找到关联位置。请确认相关服务源码已包含在工程内，且路径或 Topic 可静态解析。".into()));
        }
        let items: Vec<_> = found.iter().enumerate().map(|(i, s)| item(i, s)).collect();
        let count = found.chunk_by(|a, b| a.service == b.service).count();
        let title = format!("Service Hops  ·  {count} 个服务  /  {} 个位置", found.len());
        // In the 20261224 desktop host the anchored list closes before its
        // selection callback, returning cancellation even on Enter. The native
        // searchable picker delivers the selected key for both mouse and keyboard.
        if let Some(key) = host::pick(&title, &items)?
            && let Some(site) = key.parse::<usize>().ok().and_then(|i| found.get(i))
        {
            host::open_location(&site.path, site.line, site.column)?;
        }
        Ok(None)
    }
}
