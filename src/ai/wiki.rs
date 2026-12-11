//! Agent-friendly OKF (Open Knowledge Format) + `llms.txt` Wiki generator.
//! Produces a portable Markdown knowledge graph with YAML frontmatter (`type`, `title`,
//! `description`, `resource`, `tags`, `timestamp`), `llms.txt`, `index.md`, and `log.md`.

use super::AiAuditBundle;
use crate::hardware::HardwareReport;
use anyhow::Result;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn okf_frontmatter(
    kind: &str,
    title: &str,
    description: &str,
    resource: &str,
    tags: &[&str],
    ts: u64,
) -> String {
    let tags_yaml = tags.join(", ");
    format!(
        "---\ntype: {}\ntitle: \"{}\"\ndescription: \"{}\"\nresource: \"{}\"\ntags: [{}]\ntimestamp: {}\n---\n\n",
        kind, title, description, resource, tags_yaml, ts
    )
}

/// Renders a concise Markdown summary suitable for clipboard copy ("Copy Result").
pub fn render_summary_markdown(bundle: &AiAuditBundle, hw: Option<&HardwareReport>) -> String {
    let mut out = String::new();
    out.push_str("# LLMs Drive Analyzer Summary\n\n");
    out.push_str(&format!(
        "- **Scan Mode:** `{}` ({:.2}s)\n- **Artifacts:** {} (~{} est. tokens)\n- **Config Doctor:** {} errors, {} warnings, {} infos\n- **Multi-Harness Overlaps:** {} groups ({} drifted, {} mirrored, {} shadowed, {} symlinked)\n",
        bundle.scan.mode,
        bundle.scan.scan_seconds,
        bundle.scan.total_artifacts,
        bundle.scan.total_tokens_est,
        bundle.doctor.errors,
        bundle.doctor.warnings,
        bundle.doctor.infos,
        bundle.multi_harness.total_groups,
        bundle.multi_harness.drifted_count,
        bundle.multi_harness.mirrored_count,
        bundle.multi_harness.shadow_count,
        bundle.multi_harness.symlinked_count
    ));
    if let Some(h) = hw {
        out.push_str(&format!(
            "- **Hardware:** {} ({} threads) | RAM {:.1}/{:.1} GB | RAM BW {:.1} GB/s | Disk Cold {:?} MB/s | Cached {:?} MB/s\n",
            h.cpu_brand,
            h.logical_cores,
            h.ram_available_gb,
            h.ram_total_gb,
            h.benchmark.ram_bandwidth_gb_s,
            h.benchmark.disk_cold_read_mb_s.map(|v| v.round()),
            h.benchmark.disk_cached_read_mb_s.map(|v| v.round())
        ));
    }
    out
}

/// Exports a full OKF-compliant Markdown wiki + `llms.txt` into `out_dir`.
pub fn export_okf_wiki(
    out_dir: &Path,
    bundle: &AiAuditBundle,
    hw: Option<&HardwareReport>,
) -> Result<PathBuf> {
    fs::create_dir_all(out_dir)?;
    let ts = unix_timestamp();

    // 1. llms.txt (agent discovery entrypoint)
    let llms_txt = format!(
        "# LLMs Drive Analyzer Knowledge Base\n\n\
        > Portable OKF-compliant AI ecosystem audit, Config Doctor diagnostics, multi-harness drift graph, and measured local LLM hardware capacity.\n\n\
        ## Index\n\
        - [Index](./index.md): Master overview and links\n\
        - [Harnesses & Artifacts](./harnesses.md): {} discovered artifacts (~{} tokens)\n\
        - [Config Doctor](./doctor.md): {} errors, {} warnings\n\
        - [Multi-Harness & Drift](./drift.md): {} overlap groups ({} drifted)\n\
        - [Hardware & Capacity](./hardware.md): Measured CPU, RAM, GPU/VRAM, disk cold/cached, and parameter matrix\n\
        - [Audit Log](./log.md): Chronological run history\n",
        bundle.scan.total_artifacts,
        bundle.scan.total_tokens_est,
        bundle.doctor.errors,
        bundle.doctor.warnings,
        bundle.multi_harness.total_groups,
        bundle.multi_harness.drifted_count
    );
    fs::write(out_dir.join("llms.txt"), llms_txt)?;

    // 2. index.md
    let mut index_md = okf_frontmatter(
        "index",
        "AI Ecosystem Knowledge Index",
        "Master OKF index for local AI harnesses, MCPs, skills, rules, drift, and hardware.",
        "llms-drive-analyzer",
        &["okf", "ai-ecosystem", "index"],
        ts,
    );
    index_md.push_str(&render_summary_markdown(bundle, hw));
    index_md.push_str("\n## Wiki Pages\n");
    index_md.push_str("- [[harnesses]] — Discovered harnesses, skills, rules, plugins, MCPs\n");
    index_md.push_str("- [[doctor]] — Config Doctor diagnostics and suggested fixes\n");
    index_md.push_str("- [[drift]] — Multi-harness overlaps, shadows, and git diffs\n");
    index_md.push_str("- [[hardware]] — Measured hardware profile & LLM capacity matrix\n");
    index_md.push_str("- [[log]] — Chronological audit log\n");
    fs::write(out_dir.join("index.md"), index_md)?;

    // 3. harnesses.md
    let mut harnesses_md = okf_frontmatter(
        "catalog",
        "Discovered AI Harnesses & Artifacts",
        "Complete inventory of discovered AI configs, skills, rules, plugins, hooks, MCPs, and models.",
        "llms-drive-analyzer/scan",
        &["okf", "harnesses", "mcp", "skills"],
        ts,
    );
    harnesses_md.push_str("# Harnesses & Artifacts\n\n");
    for (h, count) in &bundle.scan.by_harness {
        harnesses_md.push_str(&format!("- **{}:** {} artifacts\n", h, count));
    }
    harnesses_md.push_str("\n## Artifacts\n\n");
    for a in &bundle.scan.artifacts {
        harnesses_md.push_str(&format!(
            "- **{}** (`{}` · `{}` · `{}` · ~{} tok): `{}`\n",
            a.canonical_name,
            a.harness.as_str(),
            a.kind.as_str(),
            a.scope.as_str(),
            a.tokens_est,
            a.path
        ));
    }
    fs::write(out_dir.join("harnesses.md"), harnesses_md)?;

    // 4. doctor.md
    let mut doctor_md = okf_frontmatter(
        "diagnostics",
        "Config Doctor Diagnostics",
        "Spec-linter findings across MCPs, plugins, skills, rules, and hooks.",
        "llms-drive-analyzer/doctor",
        &["okf", "doctor", "linter"],
        ts,
    );
    doctor_md.push_str("# Config Doctor\n\n");
    if bundle.doctor.diagnostics.is_empty() {
        doctor_md.push_str("No configuration issues detected.\n");
    } else {
        for d in &bundle.doctor.diagnostics {
            doctor_md.push_str(&format!(
                "- **[{}] `{}`** ({}) `{}`\n  - Issue: {}\n  - Fix: {}\n",
                d.severity.as_str(),
                d.rule_id,
                d.harness,
                d.path,
                d.message,
                d.suggested_fix
            ));
        }
    }
    fs::write(out_dir.join("doctor.md"), doctor_md)?;

    // 5. drift.md
    let mut drift_md = okf_frontmatter(
        "drift",
        "Multi-Harness Overlaps & Drift",
        "Symlinks, cross-harness mirrors, precedence shadows, and unified git diffs.",
        "llms-drive-analyzer/drift",
        &["okf", "drift", "multi-harness"],
        ts,
    );
    drift_md.push_str("# Multi-Harness & Drift\n\n");
    for g in &bundle.multi_harness.groups {
        drift_md.push_str(&format!(
            "## {} — {}\n- Harnesses: {}\n- Recommendation: {}\n",
            g.canonical_name,
            g.overlap_kind.as_str(),
            g.harnesses.join(", "),
            g.recommendation
        ));
        for p in &g.paths {
            drift_md.push_str(&format!("  - `{}`\n", p));
        }
        if let Some(diff) = &g.unified_diff {
            drift_md.push_str(&format!("\n```diff\n{}\n```\n\n", diff));
        }
    }
    fs::write(out_dir.join("drift.md"), drift_md)?;

    // 6. hardware.md
    let mut hw_md = okf_frontmatter(
        "hardware",
        "Hardware Profile & Local LLM Capacity",
        "Measured CPU, RAM, multi-vendor GPU/VRAM, cold/cached disk throughput, and parameter matrix.",
        "llms-drive-analyzer/hardware",
        &["okf", "hardware", "benchmark", "local-llm"],
        ts,
    );
    hw_md.push_str("# Hardware & Local LLM Capacity\n\n");
    if let Some(h) = hw {
        hw_md.push_str(&format!(
            "- **OS / Arch:** {} ({})\n- **CPU:** {} ({} threads)\n- **RAM:** {:.1} / {:.1} GB available\n- **RAM Bandwidth:** {:.1} GB/s\n- **CPU Compute:** {:.1} GFLOPS\n- **Disk Cold Read:** {:?} MB/s\n- **Disk Cached Read:** {:?} MB/s\n\n",
            h.os,
            h.arch,
            h.cpu_brand,
            h.logical_cores,
            h.ram_available_gb,
            h.ram_total_gb,
            h.benchmark.ram_bandwidth_gb_s,
            h.benchmark.cpu_fp32_gflops,
            h.benchmark.disk_cold_read_mb_s.map(|v| v.round()),
            h.benchmark.disk_cached_read_mb_s.map(|v| v.round())
        ));
        hw_md.push_str("## Capacity Matrix (8k context)\n\n| Params | Quant | Weights GB | Total GB | Fit | Est. CPU tok/s |\n| :--- | :--- | ---: | ---: | :--- | ---: |\n");
        for c in &h.capacity_matrix {
            hw_md.push_str(&format!(
                "| {:.0}B | {} | {:.1} | {:.1} | {} | {} |\n",
                c.params_b,
                c.quant,
                c.est_weights_gb,
                c.est_total_gb_8k_ctx,
                c.fit,
                c.est_cpu_tok_s
                    .map(|v| format!("{:.1}", v))
                    .unwrap_or_else(|| "-".to_string())
            ));
        }
    } else {
        hw_md.push_str("Hardware benchmark not run for this export.\n");
    }
    fs::write(out_dir.join("hardware.md"), hw_md)?;

    // 7. log.md (append-only chronological log)
    let log_path = out_dir.join("log.md");
    let exists = log_path.exists();
    let mut log_f = OpenOptions::new().create(true).append(true).open(&log_path)?;
    if !exists {
        write!(
            log_f,
            "{}",
            okf_frontmatter(
                "log",
                "Audit History Log",
                "Chronological log of AI ecosystem audits.",
                "llms-drive-analyzer/log",
                &["okf", "log"],
                ts
            )
        )?;
    }
    writeln!(
        log_f,
        "- `[{}]` mode=`{}` artifacts={} doctor_errors={} drifted={}",
        ts,
        bundle.scan.mode,
        bundle.scan.total_artifacts,
        bundle.doctor.errors,
        bundle.multi_harness.drifted_count
    )?;

    // 8. Self-contained interactive HTML report for humans (while agents read llms.txt & OKF .md)
    let html_report = render_self_contained_html(bundle, hw);
    fs::write(out_dir.join("report.html"), html_report)?;

    Ok(out_dir.to_path_buf())
}

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_self_contained_html(bundle: &AiAuditBundle, hw: Option<&HardwareReport>) -> String {
    let mut rows = String::new();
    for d in &bundle.doctor.diagnostics {
        rows.push_str(&format!(
            "<tr><td><strong>{}</strong></td><td><code>{}</code></td><td>{}</td><td>{}<br/><small>{}</small></td></tr>",
            esc_html(d.severity.as_str()),
            esc_html(&d.rule_id),
            esc_html(&d.harness),
            esc_html(&d.message),
            esc_html(&d.path)
        ));
    }
    let hw_line = hw
        .map(|h| {
            format!(
                "{} ({} threads) · RAM {:.1}/{:.1} GB · RAM BW {:.1} GB/s",
                esc_html(&h.cpu_brand),
                h.logical_cores,
                h.ram_available_gb,
                h.ram_total_gb,
                h.benchmark.ram_bandwidth_gb_s
            )
        })
        .unwrap_or_else(|| "Not benchmarked".to_string());

    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"/><title>LLMs Drive Analyzer Report</title>\
        <style>:root{{color-scheme:light dark;font-family:system-ui,sans-serif}}body{{max-width:1100px;margin:24px auto;padding:0 16px}}\
        .kpis{{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:12px;margin:16px 0}}\
        .kpi{{border:1px solid #8884;border-radius:8px;padding:12px}}table{{width:100%;border-collapse:collapse;margin-top:12px}}\
        th,td{{text-align:left;padding:8px;border-bottom:1px solid #8883;vertical-align:top}}</style></head><body>\
        <h1>LLMs Drive Analyzer — Audit Report</h1><p>{}</p>\
        <div class=\"kpis\">\
          <div class=\"kpi\"><small>Artifacts</small><h2>{}</h2></div>\
          <div class=\"kpi\"><small>Est. Tokens</small><h2>~{}k</h2></div>\
          <div class=\"kpi\"><small>Doctor Errors</small><h2>{}</h2></div>\
          <div class=\"kpi\"><small>Drifted Groups</small><h2>{}</h2></div>\
        </div>\
        <h2>Config Doctor Diagnostics ({} total)</h2>\
        <table><thead><tr><th>Severity</th><th>Rule</th><th>Harness</th><th>Details</th></tr></thead><tbody>{}</tbody></table>\
        </body></html>",
        hw_line,
        bundle.scan.total_artifacts,
        bundle.scan.total_tokens_est / 1000,
        bundle.doctor.errors,
        bundle.multi_harness.drifted_count,
        bundle.doctor.diagnostics.len(),
        rows
    )
}
