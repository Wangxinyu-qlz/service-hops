use openidea_plugin::Project;
use std::collections::HashMap;

// A harness may contain several independently built backends and frontend apps.
pub struct Services<'p> {
    root: String,
    project: &'p Project,
    modules: HashMap<String, String>,
    packages: HashMap<String, Option<String>>,
}

impl<'p> Services<'p> {
    pub fn new(project: &'p Project, root: String) -> Self {
        Self {
            root: root.replace('\\', "/"),
            project,
            modules: HashMap::new(),
            packages: HashMap::new(),
        }
    }

    pub fn name(&mut self, path: &str) -> String {
        let path = path.replace('\\', "/");
        let dir = path.rsplit_once('/').map_or("", |x| x.0);
        if path.ends_with(".java") {
            let module = dir
                .rsplit_once("/src/")
                .map_or_else(|| self.fallback(dir), |(base, _)| base);
            return self
                .modules
                .entry(module.to_owned())
                .or_insert_with(|| {
                    for prefix in ["src/main/resources/", ""] {
                        for name in ["application", "bootstrap"] {
                            for ext in ["yml", "yaml", "properties"] {
                                let file = format!("{module}/{prefix}{name}.{ext}");
                                if self.project.exists(&file).unwrap_or(false)
                                    && let Ok(text) = self.project.read_file(&file)
                                    && let Some(name) = application_name(&text)
                                {
                                    return name;
                                }
                            }
                        }
                    }
                    basename(module).into()
                })
                .clone();
        }
        let mut base = dir;
        while base.len() >= self.root.len() {
            if path.ends_with(".py") {
                if ["pyproject.toml", "requirements.txt"]
                    .iter()
                    .any(|f| self.project.exists(&format!("{base}/{f}")).unwrap_or(false))
                {
                    return basename(base).into();
                }
            } else if let Some(name) = self.packages.entry(base.into()).or_insert_with(|| {
                let file = format!("{base}/package.json");
                if !self.project.exists(&file).ok()? {
                    return None;
                }
                let pkg: serde_json::Value =
                    serde_json::from_str(&self.project.read_file(&file).ok()?).ok()?;
                Some(
                    pkg["name"]
                        .as_str()
                        .filter(|v| !v.is_empty())
                        .unwrap_or(basename(base))
                        .to_owned(),
                )
            }) {
                return name.clone();
            }
            let Some((parent, _)) = base.rsplit_once('/') else {
                break;
            };
            base = parent;
        }
        basename(self.fallback(dir)).into()
    }

    fn fallback<'s>(&self, dir: &'s str) -> &'s str {
        let rel = dir
            .strip_prefix(&self.root)
            .unwrap_or(dir)
            .trim_start_matches('/');
        let parts = rel.strip_prefix("projects/").unwrap_or(rel);
        if parts.is_empty() || parts.starts_with("src/") {
            return &dir[..self.root.len().min(dir.len())];
        }
        let first = parts.split('/').next().unwrap_or(parts);
        &dir[..dir.len() - parts.len() + first.len()]
    }
}

pub fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

// Only read Spring's application name. Ignore unrelated nested "name" properties.
fn application_name(text: &str) -> Option<String> {
    let mut stack: Vec<(usize, &str)> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let indent = raw.len() - line.len();
        while stack.last().is_some_and(|(n, _)| *n >= indent) {
            stack.pop();
        }
        let Some((key, value)) = line.split_once([':', '=']) else {
            continue;
        };
        let key = key.trim();
        let value = value.split('#').next()?.trim().trim_matches(['"', '\'']);
        if value.is_empty() {
            stack.push((indent, key));
            continue;
        }
        if key != "spring.application.name"
            && !(key == "name"
                && matches!(
                    &stack[..],
                    [(_, "spring"), (_, "application")] | [(_, "spring.application")]
                ))
        {
            continue;
        }
        let name = if let Some(expr) = value.strip_prefix("${").and_then(|v| v.strip_suffix('}')) {
            expr.split_once(':')?.1
        } else {
            value
        };
        if !name.is_empty() && !name.contains(['$', '@', '{', '}']) {
            return Some(name.into());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::{host, mock::MockHost};
    #[test]
    fn nested_harness() {
        let m = MockHost::install();
        m.set_project_root(Some("/work"));
        m.add_file(
            "/work/projects/server/a/src/main/resources/bootstrap.yml",
            "db:\n  name: wrong\nspring:\n  application:\n    name: '${APP:billing}' # local",
        );
        m.add_file("/work/projects/ui/package.json", r#"{"name":"portal"}"#);
        let p = host::project_of("/work/projects/ui/package.json").unwrap();
        let mut s = Services::new(&p, "/work".into());
        assert_eq!(
            s.name("/work/projects/server/a/src/main/java/com/A.java"),
            "billing"
        );
        assert_eq!(s.name("/work/projects/server/b/src/main/java/B.java"), "b");
        assert_eq!(s.name("/work/projects/ui/app/main/view.vue"), "portal");
        assert_eq!(
            application_name("spring.application.name = orders"),
            Some("orders".into())
        );
    }
}
