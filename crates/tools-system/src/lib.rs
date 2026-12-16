//! System information tools: OS, CPU, memory, disks, battery, hardware,
//! network interfaces, processes, sensors and environment diagnostics.
//!
//! Every value comes from the host via `sysinfo` / `starship-battery` (or
//! readable sysfs files); when something is unavailable the field is `null`
//! with an explanatory note — nothing is estimated or fabricated. When the
//! engine runs hosted (`Environment::Server`) results describe the server.

use dogubako_core::prelude::*;

mod battery;
mod info;
mod util;

/// All tools provided by this crate.
pub fn tools() -> Vec<Arc<dyn Tool>> {
    let mut v = vec![system_info()];
    v.extend(info::tools());
    v
}

/// One view of System Info: section id, label and the tool that fills it.
type Section = (&'static str, &'static str, Arc<dyn Tool>);

/// One tool for every system view (overview, CPU, memory, disks, hardware,
/// OS, network interfaces, uptime, temperatures, battery); each view keeps
/// its own output.
fn system_info() -> Arc<dyn Tool> {
    let mut parts = info::sections();
    parts.push(battery::section());
    let mut keywords: Vec<String> = vec![];
    let mut params: Vec<ParamSpec> = vec![];
    for (_, _, t) in &parts {
        keywords.extend(t.spec().keywords.iter().cloned());
        for p in &t.spec().params {
            if !params.iter().any(|x| x.name == p.name) {
                params.push(p.clone());
            }
        }
    }
    keywords.sort();
    keywords.dedup();
    let section = ParamSpec::choice(
        "section",
        &parts
            .iter()
            .map(|(id, label, _)| (*id, *label))
            .collect::<Vec<_>>(),
    )
    .label("Show")
    .default_str("overview")
    .primary();
    let params = params
        .into_iter()
        .map(|p| {
            let owners: Vec<&str> = parts
                .iter()
                .filter(|(_, _, t)| t.spec().params.iter().any(|x| x.name == p.name))
                .map(|(id, _, _)| *id)
                .collect();
            p.show_if("section", &owners)
        })
        .collect::<Vec<_>>();
    let kw: Vec<&str> = keywords.iter().map(String::as_str).collect();
    let spec = ToolSpec::new("system.overview", "System Info", Category::System)
        .describe("OS, host, kernel, uptime, CPU (per-core usage, frequencies, features), memory and swap, disks, hardware model and firmware, network interfaces, temperature sensors and battery health — one view at a time, or a one-glance overview")
        .keywords(&kw)
        .param(section)
        .params(params)
        .permission(Permission::SystemInfo)
        .ui("system")
        .timeout(30);
    let parts: Arc<Vec<Section>> = Arc::new(parts);
    async_tool(spec, move |ctx, p| {
        let parts = parts.clone();
        async move {
            let which = p.str_or("section", "overview").to_string();
            let tool = parts
                .iter()
                .find(|(id, _, _)| *id == which)
                .map(|(_, _, t)| t.clone())
                .ok_or_else(|| {
                    ToolError::invalid("section", format!("unknown section '{which}'"))
                })?;
            tool.run(ctx, p).await
        }
    })
}
