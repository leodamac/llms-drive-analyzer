export function fmtBytes(b) {
  let v = Number(b || 0);
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (Math.abs(v) >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return i === 0 ? `${Math.round(v)} B` : `${v.toFixed(2)} ${units[i]}`;
}

export function fmtDate(ts) {
  if (!ts) return '-';
  try {
    return new Date(Number(ts) * 1000).toISOString().slice(0, 10);
  } catch {
    return '-';
  }
}

export function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, (c) => ({
    '&': '&amp;',
    '<': '&lt;',
    '>': '&gt;',
    '"': '&quot;',
    "'": '&#39;',
  }[c]));
}

export function createDriveDashboard(rootEl, adapter) {
  const state = {
    data: null,
    tab: 'proposals',
    filter: '',
    browseData: null,
    browsePath: '',
    searchResult: null,
    scriptText: '',
    banner: '',
    scanStatus: null,
    busy: false,
    llmOpen: false,
    llmProvider: 'ollama',
    llmEndpoint: 'http://localhost:11434/v1/chat/completions',
    llmModel: 'qwen2.5:14b',
    llmApiKey: '',
    llmGoal: 'Maximize safe reclaimed space on C: and D:, consolidate duplicate game/recomp assets, and keep active projects intact.',
  };

  function setBanner(msg) {
    state.banner = msg;
    render();
  }

  async function refreshAll() {
    state.busy = true;
    render();
    try {
      const data = await adapter.fetchDashboard();
      state.data = data;
      if (data && data.initial_tab && !state._tabSetByUser) {
        state.tab = data.initial_tab;
      }
    } catch (err) {
      state.banner = `Error loading data: ${err?.message || err}`;
    } finally {
      state.busy = false;
      render();
    }
  }

  async function openFolder(path) {
    state.tab = 'explorer';
    state._tabSetByUser = true;
    state.browsePath = path || '';
    state.searchResult = null;
    render();
    try {
      state.browseData = await adapter.browseFolder(state.browsePath);
    } catch (err) {
      state.banner = `Browse error: ${err?.message || err}`;
    }
    render();
  }

  async function runSearch(q) {
    const trimmed = q.trim();
    if (!trimmed) {
      state.searchResult = null;
      render();
      return;
    }
    try {
      state.searchResult = await adapter.searchFiles(trimmed);
      render();
    } catch (err) {
      state.banner = `Search error: ${err?.message || err}`;
    }
  }

  function buildPromptText() {
    const d = state.data;
    if (!d || d.empty) return 'Scan C:\\ and D:\\ first, then analyze and propose cleanup actions.';
    const s = d.summary || {};
    return (
      `Analyze my C:\\ and D:\\ drive scan and propose prioritized cleanup actions using \`propose_cleanup\`. ` +
      `Current totals: Safe caches ${fmtBytes(s.safe_reclaimable_bytes)}, Cross-drive duplicates ${fmtBytes(s.cross_drive_user_dup_bytes)}, ` +
      `Same-drive duplicates ${fmtBytes(s.same_drive_user_dup_bytes)}, Dev builds ${fmtBytes(s.dev_build_bytes)}. ` +
      `Check overlapping folders, large files, and duplicates, and submit proposals directly into the UI.`
    );
  }

  function renderTopbar() {
    const canMsg = adapter.capabilities?.message;
    const scanBusy = state.busy || Boolean(state.scanStatus?.running);
    return `
      <div class="topbar">
        <div class="brand">
          <h1>Drive Analyzer</h1>
          <span class="badge-rust">Rust + BLAKE3</span>
          ${state.data?.generated_at ? `<span class="muted">Scanned ${esc(state.data.generated_at.slice(0, 19).replace('T', ' '))}</span>` : ''}
        </div>
        <div class="actions">
          <input id="filterInput" type="search" placeholder="Filter current view..." value="${esc(state.filter)}" />
          <button id="btnRefresh" ${state.busy ? 'disabled' : ''}>Refresh</button>
          ${adapter.capabilities?.canScan ? `<button id="btnScan" ${scanBusy ? 'disabled' : ''}>Re-Scan C:\\ &amp; D:\\</button>` : ''}
          ${canMsg ? `<button id="btnAskAgy" class="primary">Ask Antigravity to Propose</button>` : ''}
          ${adapter.capabilities?.canLlm ? `<button id="btnToggleLlm" class="primary" title="Connect local Ollama, OpenAI, or Google Gemini">Connect LLM</button>` : ''}
        </div>
      </div>
    `;
  }

  function fmtElapsed(secs) {
    const s = Math.max(0, Math.floor(Number(secs || 0)));
    const mm = String(Math.floor(s / 60)).padStart(2, '0');
    const ss = String(s % 60).padStart(2, '0');
    return `${mm}:${ss}`;
  }

  function renderScanProgressInner() {
    const st = state.scanStatus;
    if (!st || (!st.running && st.phase !== 'error')) return '';
    const pct = Math.max(0, Math.min(100, Number(st.percent || 0)));
    const phaseLabels = {
      scanning: 'SCANNING DRIVES',
      hashing_partial: 'PARTIAL BLAKE3',
      hashing_full: 'FULL BLAKE3',
      analyzing: 'ANALYZING',
      saving: 'SAVING',
      done: 'COMPLETE',
      error: 'ERROR',
    };
    const label = phaseLabels[st.phase] || String(st.phase || 'SCANNING').toUpperCase();
    const counters = [];
    if (st.files_scanned > 0) {
      counters.push(`${Number(st.files_scanned).toLocaleString()} files (${fmtBytes(st.bytes_scanned)})`);
    }
    if (st.hash_total > 0) {
      counters.push(
        st.hash_bytes_total > 0
          ? `Hashed ${Number(st.hash_done).toLocaleString()} / ${Number(st.hash_total).toLocaleString()} (${fmtBytes(st.hash_bytes_done)} / ${fmtBytes(st.hash_bytes_total)})`
          : `Hashed ${Number(st.hash_done).toLocaleString()} / ${Number(st.hash_total).toLocaleString()} candidates`
      );
    }
    return `
      <div class="progress-panel">
        <div class="progress-header">
          <div>
            <span class="pill ${st.phase === 'error' ? 'pill-caution' : 'pill-safe'}">${esc(label)}</span>
            <strong style="margin-left:8px;">${esc(st.message || 'Scanning...')}</strong>
          </div>
          <div class="num"><strong>${pct.toFixed(1)}%</strong> · <span class="muted">${fmtElapsed(st.elapsed_seconds)}</span></div>
        </div>
        <div class="progress-track">
          <div class="progress-bar" style="width:${pct.toFixed(1)}%"></div>
        </div>
        ${counters.length ? `<div class="progress-meta"><span>${esc(counters.join(' · '))}</span></div>` : ''}
      </div>
    `;
  }

  function setScanStatus(st) {
    state.scanStatus = st;
    const slot = rootEl.querySelector('#scanProgressSlot');
    if (slot) {
      slot.innerHTML = renderScanProgressInner();
    }
    const btn = rootEl.querySelector('#btnScan');
    if (btn) {
      btn.disabled = Boolean(state.busy || st?.running);
    }
  }

  function renderKPIs() {
    const d = state.data;
    if (!d || d.empty) {
      return `<div class="panel"><h2>No Scan Loaded</h2><p class="muted">${esc(d?.message || 'Run a scan of C:\\ and D:\\ to inspect space usage and duplicates.')}</p></div>`;
    }
    const s = d.summary || {};
    const drives = d.drives || [];
    const totalUsed = drives.reduce((a, x) => a + (x.used_bytes || 0), 0);
    const totalFree = drives.reduce((a, x) => a + (x.free_bytes || 0), 0);
    const props = d.proposals || [];
    const approved = props.filter((p) => p.status === 'approved');
    const approvedBytes = approved.reduce((a, p) => a + (p.estimated_bytes || 0), 0);

    const cards = [
      { lbl: 'Total Used / Free', val: fmtBytes(totalUsed), sub: `${fmtBytes(totalFree)} free across ${drives.length} drive(s)` },
      { lbl: 'Safe Caches & Temp', val: fmtBytes(s.safe_reclaimable_bytes), sub: 'Google DriveFS, GPU caches, Temp, Recycle Bin' },
      { lbl: 'Cross-Drive Dups', val: fmtBytes(s.cross_drive_user_dup_bytes), sub: 'Exact BLAKE3 matches on C: & D:' },
      { lbl: 'Same-Drive Dups', val: fmtBytes(s.same_drive_user_dup_bytes), sub: 'Exact BLAKE3 matches on same drive' },
      { lbl: 'Approved Queue', val: fmtBytes(approvedBytes), sub: `${approved.length} approved / ${props.length} total proposals` },
    ];
    return `<div class="kpis">${cards.map((c) => `
      <div class="kpi">
        <div class="lbl">${esc(c.lbl)}</div>
        <div class="val">${esc(c.val)}</div>
        <div class="sub">${esc(c.sub)}</div>
      </div>
    `).join('')}</div>`;
  }

  function renderTabs() {
    const tabs = [
      ['proposals', 'What We Can Do (Proposals & AI)'],
      ['overview', 'Overview & Space'],
      ['explorer', 'Folder Explorer'],
      ['duplicates', 'Duplicates'],
      ['redundancies', 'Caches & Redundancies'],
    ];
    return `<div class="tabs">${tabs.map(([id, label]) => `
      <button class="tab ${state.tab === id ? 'active' : ''}" data-tab="${id}">${esc(label)}</button>
    `).join('')}</div>`;
  }

  function renderProposalsTab() {
    const props = (state.data?.proposals || []).filter((p) => {
      if (!state.filter) return true;
      return JSON.stringify(p).toLowerCase().includes(state.filter.toLowerCase());
    });

    const llmDrawer = adapter.capabilities?.canLlm && state.llmOpen ? `
      <div class="panel">
        <div class="panel-head">
          <h2>Ask an LLM to Analyze &amp; Propose Cleanups</h2>
          <span class="muted">Results are saved directly to proposals.json</span>
        </div>
        <div class="llm-form">
          <label>Provider
            <select id="llmProvider">
              <option value="ollama" ${state.llmProvider === 'ollama' ? 'selected' : ''}>Ollama (Local)</option>
              <option value="openai_compat" ${state.llmProvider === 'openai_compat' ? 'selected' : ''}>OpenAI / LM Studio / OpenRouter</option>
              <option value="gemini" ${state.llmProvider === 'gemini' ? 'selected' : ''}>Google Gemini API</option>
            </select>
          </label>
          <label>Endpoint URL
            <input id="llmEndpoint" value="${esc(state.llmEndpoint)}" />
          </label>
          <label>Model
            <input id="llmModel" value="${esc(state.llmModel)}" />
          </label>
          <label>API Key (optional for Ollama)
            <input id="llmApiKey" type="password" value="${esc(state.llmApiKey)}" placeholder="sk-... or AIza..." />
          </label>
        </div>
        <div style="margin-top:8px;">
          <label style="display:block;font-size:11.5px;color:var(--fg-muted);margin-bottom:4px;">Goal / Instructions</label>
          <textarea id="llmGoal" rows="2" style="width:100%;">${esc(state.llmGoal)}</textarea>
        </div>
        <div style="margin-top:10px;display:flex;gap:8px;">
          <button id="btnRunLlm" class="primary" ${state.busy ? 'disabled' : ''}>Run LLM Analysis</button>
          <button id="btnCopyPrompt">Copy Prompt for External LLM</button>
        </div>
      </div>
    ` : '';

    const scriptSection = state.scriptText ? `
      <div class="panel">
        <div class="panel-head">
          <h2>Safe Recycle-Bin PowerShell Script (Dry-Run by Default)</h2>
          <div style="display:flex;gap:8px;">
            <button id="btnCopyScript">Copy Script</button>
            <button id="btnCloseScript">Close</button>
          </div>
        </div>
        <pre class="codebox">${esc(state.scriptText)}</pre>
      </div>
    ` : '';

    return `
      ${llmDrawer}
      ${scriptSection}
      <div class="panel">
        <div class="panel-head">
          <h2>Actionable Cleanup Proposals (${props.length})</h2>
          <div style="display:flex;flex-wrap:wrap;gap:8px;">
            ${adapter.capabilities?.updateModelContext ? `<button id="btnAttachSummary">Attach Summary to Next Message</button>` : ''}
            <button id="btnExportApproved" class="safe-btn">Generate Approved Recycle-Bin Script</button>
          </div>
        </div>
        <p class="muted" style="margin-top:0;">Nothing is ever deleted automatically. Click <strong>Queue for Cleanup</strong> on items you want, then click <strong>Generate Approved Recycle-Bin Script</strong> to preview and run.</p>
        <div class="proposal-grid">
          ${props.length ? props.map((p) => `
            <div class="proposal-card ${esc(p.status)}">
              <div style="display:flex;flex-wrap:wrap;justify-content:space-between;gap:8px;align-items:center;">
                <div>
                  <span class="pill pill-${esc(p.tier)}">${esc(p.tier.toUpperCase())}</span>
                  <span class="pill pill-src">${esc(p.source)}</span>
                  <span class="pill">${esc(p.status.toUpperCase())}</span>
                  <strong style="margin-left:6px;">${esc(p.title)}</strong>
                </div>
                <div style="display:flex;gap:6px;align-items:center;">
                  <strong>${fmtBytes(p.estimated_bytes)}</strong>
                  <button class="safe-btn btn-status" data-id="${esc(p.id)}" data-status="${p.status === 'approved' ? 'pending' : 'approved'}" title="Include in the generated Recycle-Bin cleanup script (does not delete files immediately)">${p.status === 'approved' ? 'Queued \u2713' : 'Queue for Cleanup'}</button>
                  <button class="btn-status" data-id="${esc(p.id)}" data-status="${p.status === 'dismissed' ? 'pending' : 'dismissed'}" title="Mark as skipped so future scans remember you want to keep these files">${p.status === 'dismissed' ? 'Restore' : 'Skip (Keep Files)'}</button>
                  <button class="ghost-btn btn-del-prop" data-id="${esc(p.id)}" title="Removes this suggestion card from the list only; does not delete any files on disk">Discard Card</button>
                </div>
              </div>
              <p style="margin:8px 0 6px;">${esc(p.rationale)}</p>
              ${p.keep_path ? `<div class="mono" style="color:var(--green);margin-bottom:4px;">KEEP: ${esc(p.keep_path)}</div>` : ''}
              <div class="mono muted">TARGET PATHS (${(p.paths || []).length}): ${(p.paths || []).map((x) => esc(x)).join(' · ')}</div>
              <details style="margin-top:6px;">
                <summary class="muted" style="cursor:pointer;">Preview Recycle-Bin PowerShell</summary>
                <pre class="codebox" style="margin-top:6px;">${esc(p.command_preview)}</pre>
              </details>
            </div>
          `).join('') : `<div class="muted">No proposals match the filter yet.</div>`}
        </div>
      </div>
    `;
  }

  function renderOverviewTab() {
    const d = state.data;
    if (!d || d.empty) return '';
    const q = state.filter.toLowerCase();
    const driveCards = (d.drives || []).map((drv) => {
      const pct = drv.total_bytes ? ((drv.used_bytes / drv.total_bytes) * 100).toFixed(1) : '0';
      const cats = (d.categories_by_drive || {})[drv.drive_label] || [];
      const maxCat = cats.length ? cats[0].bytes : 1;
      return `
        <div class="panel">
          <div class="panel-head">
            <h2>${esc(drv.root)}</h2>
            <span class="muted">${fmtBytes(drv.used_bytes)} used / ${fmtBytes(drv.total_bytes)} (${pct}%)</span>
          </div>
          <div class="bar-track"><div class="bar-fill" style="width:${pct}%"></div></div>
          <div class="muted" style="margin-bottom:10px;">Scanned ${Number(drv.scanned_files).toLocaleString()} files (${fmtBytes(drv.scanned_bytes)}) in ${drv.scan_seconds}s · Free: ${fmtBytes(drv.free_bytes)}</div>
          ${cats.map((c) => `
            <div class="cat-row">
              <span>${esc(c.category)}</span>
              <div class="bar-track" style="height:7px;margin:0;"><div class="cat-fill" style="width:${((c.bytes / maxCat) * 100).toFixed(1)}%"></div></div>
              <span class="num">${fmtBytes(c.bytes)}</span>
            </div>
          `).join('')}
        </div>
      `;
    }).join('');

    const allFiles = [];
    for (const [drv, list] of Object.entries(d.top_files_by_drive || {})) {
      for (const fl of list) {
        if (q && !fl.path.toLowerCase().includes(q)) continue;
        allFiles.push({ drv, ...fl });
      }
    }
    allFiles.sort((a, b) => b.size - a.size);

    return `
      <div class="drive-grid">${driveCards}</div>
      <div class="panel">
        <div class="panel-head"><h2>Top Largest Files</h2></div>
        <table>
          <thead><tr><th>Drive</th><th>Path</th><th class="num">Size</th><th>Scope</th><th>Modified</th></tr></thead>
          <tbody>
            ${allFiles.slice(0, 40).map((f) => `
              <tr>
                <td>${esc(f.drv)}</td>
                <td class="mono">${esc(f.path)}</td>
                <td class="num">${fmtBytes(f.size)}</td>
                <td><span class="pill">${esc(f.scope)}</span></td>
                <td>${fmtDate(f.mtime)}</td>
              </tr>
            `).join('')}
          </tbody>
        </table>
      </div>
    `;
  }

  function renderExplorerTab() {
    const b = state.browseData;
    const roots = state.data?.roots || ['C:\\', 'D:\\'];
    const quickPaths = [
      ...roots,
      'C:\\Users\\Moncho\\AppData\\Local',
      'C:\\Users\\Moncho\\Games',
      'D:\\Downloads',
      'D:\\Documents\\Trabajo\\personal\\SavageWindRecomp\\build',
      'D:\\Games',
      'D:\\Software',
    ];
    const parts = state.browsePath ? state.browsePath.replace(/\\+$/, '').split('\\') : [];
    const crumbs = [`<button class="crumb" data-browse="">Roots</button>`];
    let acc = '';
    parts.forEach((p, idx) => {
      acc = idx === 0 ? `${p}\\` : `${acc.replace(/\\+$/, '')}\\${p}`;
      crumbs.push(`<span class="muted">&rsaquo;</span><button class="crumb" data-browse="${esc(acc)}">${esc(p)}</button>`);
    });

    const sr = state.searchResult;
    const searchSection = sr ? `
      <div class="panel">
        <div class="panel-head">
          <h2>Search Results</h2>
          <button id="btnClearSearch">Back to Folder View</button>
        </div>
        <table>
          <thead><tr><th>Type</th><th>Path (Click folder to open)</th><th class="num">Size</th></tr></thead>
          <tbody>
            ${(sr.folders || []).slice(0, 30).map((f) => `<tr><td><span class="pill">Folder</span></td><td class="mono"><a href="#" class="browse-link" data-browse="${esc(f.path)}" style="color:var(--accent);">${esc(f.path)}</a></td><td class="num">${fmtBytes(f.bytes)}</td></tr>`).join('')}
            ${(sr.files || []).slice(0, 30).map((f) => `<tr><td><span class="pill">File</span></td><td class="mono">${esc(f.path)}</td><td class="num">${fmtBytes(f.size)}</td></tr>`).join('')}
          </tbody>
        </table>
      </div>
    ` : '';

    const subdirs = b?.subdirs || [];
    const maxSub = subdirs.length ? subdirs[0].bytes : 1;

    return `
      <div class="panel">
        <div class="panel-head">
          <h2>Interactive Folder Explorer</h2>
          <div style="display:flex;gap:8px;align-items:center;">
            <input id="searchBox" type="search" placeholder="Search indexed paths..." />
            <button id="btnRunSearch">Search</button>
            ${adapter.capabilities?.updateModelContext && state.browsePath ? `<button id="btnAttachFolder">Attach Folder to Chat</button>` : ''}
          </div>
        </div>
        <div class="quick-chips">
          ${quickPaths.map((qp) => `<button class="crumb" data-browse="${esc(qp)}">${esc(qp)}</button>`).join('')}
        </div>
        <div class="crumbs">${crumbs.join('')}</div>
        ${searchSection}
        ${!sr ? `
          <table>
            <thead><tr><th>Subfolder</th><th style="width:28%;">Share</th><th class="num">Size</th><th class="num">Files</th></tr></thead>
            <tbody>
              ${subdirs.length ? subdirs.map((sd) => `
                <tr>
                  <td class="mono"><a href="#" class="browse-link" data-browse="${esc(sd.path)}" style="color:var(--accent);text-decoration:none;">📁 ${esc(sd.name || sd.path)}</a></td>
                  <td><div class="bar-track" style="height:7px;margin:0;"><div class="bar-fill" style="width:${((sd.bytes / maxSub) * 100).toFixed(1)}%"></div></div></td>
                  <td class="num">${fmtBytes(sd.bytes)}</td>
                  <td class="num">${Number(sd.files).toLocaleString()}</td>
                </tr>
              `).join('') : `<tr><td colspan="4" class="muted">Click a drive root or quick path above to inspect folders.</td></tr>`}
            </tbody>
          </table>
          ${(b?.top_files || []).length ? `
            <h3 style="margin:14px 0 8px;font-size:13.5px;">Largest Direct Files in ${esc(state.browsePath)}</h3>
            <table>
              <thead><tr><th>File</th><th class="num">Size</th><th>Scope</th><th>Modified</th></tr></thead>
              <tbody>
                ${b.top_files.map((fl) => `<tr><td class="mono">${esc(fl.name)}</td><td class="num">${fmtBytes(fl.size)}</td><td><span class="pill">${esc(fl.scope)}</span></td><td>${fmtDate(fl.mtime)}</td></tr>`).join('')}
              </tbody>
            </table>
          ` : ''}
        ` : ''}
      </div>
    `;
  }

  function renderDuplicatesTab() {
    const dup = state.data?.duplicates;
    if (!dup) return '';
    const q = state.filter.toLowerCase();
    const match = (x) => !q || JSON.stringify(x).toLowerCase().includes(q);
    const ov = (dup.overlapping_folders || []).filter(match);
    const cd = (dup.cross_drive_user || []).filter(match);
    const sd = (dup.same_drive_user || []).filter(match);

    return `
      <div class="panel">
        <div class="panel-head"><h2>Overlapping / Duplicate Folder Pairs (${ov.length})</h2></div>
        <table>
          <thead><tr><th>Folder A</th><th>Folder B</th><th class="num">Shared Files</th><th class="num">Shared Size</th><th>Action</th></tr></thead>
          <tbody>
            ${ov.slice(0, 35).map((p, idx) => `
              <tr>
                <td class="mono">${esc(p.dir_a)}</td>
                <td class="mono">${esc(p.dir_b)}</td>
                <td class="num">${p.shared_files}</td>
                <td class="num">${fmtBytes(p.shared_bytes)}</td>
                <td><button class="btn-propose-ov" data-idx="${idx}">Propose</button></td>
              </tr>
            `).join('')}
          </tbody>
        </table>
      </div>

      <div class="panel">
        <div class="panel-head"><h2>Cross-Drive User Duplicates (${fmtBytes(dup.summary?.cross_drive_reclaimable_bytes)})</h2></div>
        <table>
          <thead><tr><th>File</th><th class="num">Copies</th><th class="num">Reclaimable</th><th>Suggested Keep</th><th>Duplicate Copies</th></tr></thead>
          <tbody>
            ${cd.slice(0, 40).map((g) => `
              <tr>
                <td class="mono">${esc(g.name)}</td>
                <td class="num">${g.count}</td>
                <td class="num">${fmtBytes(g.reclaimable_bytes)}</td>
                <td class="mono" style="color:var(--green);">${esc(g.suggested_keep)}</td>
                <td class="mono">${(g.copies || []).filter((c) => c.path !== g.suggested_keep).slice(0, 3).map((c) => esc(c.path)).join('<br>')}</td>
              </tr>
            `).join('')}
          </tbody>
        </table>
      </div>

      <div class="panel">
        <div class="panel-head"><h2>Same-Drive User Duplicates (${fmtBytes(dup.summary?.same_drive_reclaimable_bytes)})</h2></div>
        <table>
          <thead><tr><th>File</th><th class="num">Copies</th><th class="num">Reclaimable</th><th>Suggested Keep</th><th>Duplicate Copies</th></tr></thead>
          <tbody>
            ${sd.slice(0, 40).map((g) => `
              <tr>
                <td class="mono">${esc(g.name)}</td>
                <td class="num">${g.count}</td>
                <td class="num">${fmtBytes(g.reclaimable_bytes)}</td>
                <td class="mono" style="color:var(--green);">${esc(g.suggested_keep)}</td>
                <td class="mono">${(g.copies || []).filter((c) => c.path !== g.suggested_keep).slice(0, 3).map((c) => esc(c.path)).join('<br>')}</td>
              </tr>
            `).join('')}
          </tbody>
        </table>
      </div>
    `;
  }

  function renderRedundanciesTab() {
    const d = state.data;
    if (!d || d.empty) return '';
    const q = state.filter.toLowerCase();
    const match = (x) => !q || JSON.stringify(x).toLowerCase().includes(q);
    const safeCats = d.safe_reclaimable?.categories || [];
    const rev = d.review_candidates || {};
    const sys = d.system_info || {};

    const cacheRows = [];
    for (const c of safeCats) {
      for (const l of c.top_locations || []) {
        if (q && !l.path.toLowerCase().includes(q) && !c.category.toLowerCase().includes(q)) continue;
        cacheRows.push({ cat: c.category, ...l });
      }
    }

    return `
      <div class="panel">
        <div class="panel-head"><h2>Safe / Low-Risk Caches &amp; Temp (${fmtBytes(d.safe_reclaimable?.total_bytes)})</h2></div>
        <p class="muted" style="margin-top:0;">Note: Quit Google Drive for Desktop before clearing <code>content_cache</code>. Shader and browser caches regenerate automatically when needed.</p>
        <table>
          <thead><tr><th>Category</th><th>Location</th><th class="num">Size</th><th class="num">Files</th></tr></thead>
          <tbody>
            ${cacheRows.map((r) => `<tr><td><span class="pill pill-safe">${esc(r.cat)}</span></td><td class="mono">${esc(r.path)}</td><td class="num">${fmtBytes(r.bytes)}</td><td class="num">${Number(r.files).toLocaleString()}</td></tr>`).join('')}
          </tbody>
        </table>
      </div>

      <div class="panel">
        <div class="panel-head"><h2>Heavy Dev Build Folders (${fmtBytes(rev.dev_build_bytes)})</h2></div>
        <table>
          <thead><tr><th>Type</th><th>Path</th><th class="num">Size</th><th class="num">Files</th><th>Modified</th></tr></thead>
          <tbody>
            ${(rev.dev_build_folders || []).filter(match).map((f) => `<tr><td><span class="pill pill-review">${esc(f.kind)}</span></td><td class="mono">${esc(f.path)}</td><td class="num">${fmtBytes(f.bytes)}</td><td class="num">${Number(f.files).toLocaleString()}</td><td>${fmtDate(f.max_mtime)}</td></tr>`).join('')}
          </tbody>
        </table>
      </div>

      <div class="panel">
        <div class="panel-head"><h2>Multi-Version Software (${fmtBytes(rev.multi_version_reclaimable_bytes)}) &amp; Archive Pairs (${fmtBytes(rev.archive_extracted_reclaimable_bytes)})</h2></div>
        <table>
          <thead><tr><th>Product / Archive</th><th class="num">Est. Reclaimable</th><th>Items / Extracted Path</th></tr></thead>
          <tbody>
            ${(rev.multi_version_groups || []).filter(match).map((g) => `<tr><td>${esc(g.product_key)}</td><td class="num">${fmtBytes(g.reclaimable_bytes)}</td><td class="mono">${(g.items || []).map((i) => `${esc(i.path)} (${esc(i.version)}, ${fmtBytes(i.size)})`).join('<br>')}</td></tr>`).join('')}
            ${(rev.archive_extracted_pairs || []).filter(match).map((a) => `<tr><td class="mono">${esc(a.archive_path)}</td><td class="num">${fmtBytes(a.archive_size)}</td><td class="mono">Extracted: ${esc(a.folder_path)} (${fmtBytes(a.folder_size)})</td></tr>`).join('')}
          </tbody>
        </table>
      </div>

      <div class="panel">
        <div class="panel-head"><h2>System &amp; Virtual Memory (Do NOT Delete Manually)</h2></div>
        <table>
          <thead><tr><th>Item</th><th class="num">Size</th><th>Management Note</th></tr></thead>
          <tbody>
            <tr><td class="mono">C:\\hiberfil.sys</td><td class="num">${fmtBytes(sys.hiberfil_bytes)}</td><td><code>powercfg /h off</code> (elevated)</td></tr>
            <tr><td class="mono">C:\\pagefile.sys</td><td class="num">${fmtBytes(sys.pagefile_bytes)}</td><td>Managed virtual memory</td></tr>
            <tr><td class="mono">C:\\swapfile.sys</td><td class="num">${fmtBytes(sys.swapfile_bytes)}</td><td>UWP swap file</td></tr>
            <tr><td class="mono">C:\\Windows\\WinSxS (logical)</td><td class="num">${fmtBytes(sys.winsxs_bytes)}</td><td><code>dism /Online /Cleanup-Image /StartComponentCleanup</code></td></tr>
            <tr><td class="mono">C:\\Windows\\Installer</td><td class="num">${fmtBytes(sys.windows_installer_bytes)}</td><td>MSI cache (keep)</td></tr>
          </tbody>
        </table>
      </div>
    `;
  }

  function render() {
    let bodyHtml = '';
    if (state.tab === 'proposals') bodyHtml = renderProposalsTab();
    else if (state.tab === 'overview') bodyHtml = renderOverviewTab();
    else if (state.tab === 'explorer') bodyHtml = renderExplorerTab();
    else if (state.tab === 'duplicates') bodyHtml = renderDuplicatesTab();
    else if (state.tab === 'redundancies') bodyHtml = renderRedundanciesTab();

    rootEl.innerHTML = `
      ${renderTopbar()}
      <div class="wrap">
        <div id="scanProgressSlot">${renderScanProgressInner()}</div>
        ${state.banner ? `<div class="status-banner">${esc(state.banner)}</div>` : ''}
        ${renderKPIs()}
        ${renderTabs()}
        ${bodyHtml}
      </div>
    `;

    bindEvents();
  }

  function bindEvents() {
    rootEl.querySelector('#filterInput')?.addEventListener('input', (e) => {
      state.filter = e.target.value;
      render();
      const el = rootEl.querySelector('#filterInput');
      if (el) { el.focus(); el.setSelectionRange(el.value.length, el.value.length); }
    });

    rootEl.querySelector('#btnRefresh')?.addEventListener('click', refreshAll);

    rootEl.querySelector('#btnScan')?.addEventListener('click', async () => {
      state.banner = '';
      setScanStatus({
        running: true,
        phase: 'scanning',
        percent: 1,
        elapsed_seconds: 0,
        files_scanned: 0,
        bytes_scanned: 0,
        hash_done: 0,
        hash_total: 0,
        hash_bytes_done: 0,
        hash_bytes_total: 0,
        message: 'Starting read-only scan of C:\\ and D:\\...',
      });
      try {
        await adapter.runScan(['C:\\', 'D:\\'], setScanStatus);
        setScanStatus(null);
        await refreshAll();
        setBanner('Scan complete.');
      } catch (err) {
        setScanStatus(null);
        setBanner(`Scan error: ${err?.message || err}`);
      }
    });

    rootEl.querySelector('#btnAskAgy')?.addEventListener('click', async () => {
      try {
        await adapter.askAntigravity(buildPromptText());
        setBanner('Sent analysis request to Antigravity.');
      } catch (err) {
        setBanner(`Message error: ${err?.message || err}`);
      }
    });

    rootEl.querySelector('#btnAttachSummary')?.addEventListener('click', async () => {
      try {
        await adapter.attachContext(buildPromptText());
        setBanner('Attached drive summary to your next message.');
      } catch (err) {
        setBanner(`Context attach error: ${err?.message || err}`);
      }
    });

    rootEl.querySelector('#btnAttachFolder')?.addEventListener('click', async () => {
      const b = state.browseData;
      const info = b ? `Folder ${b.path}: ${fmtBytes(b.bytes)} across ${b.files} files. Top subfolders: ${(b.subdirs || []).slice(0, 6).map((x) => `${x.name} (${fmtBytes(x.bytes)})`).join(', ')}` : state.browsePath;
      try {
        await adapter.attachContext(info);
        setBanner(`Attached folder ${state.browsePath} to your next message.`);
      } catch (err) {
        setBanner(`Context attach error: ${err?.message || err}`);
      }
    });

    rootEl.querySelector('#btnToggleLlm')?.addEventListener('click', () => {
      state.llmOpen = !state.llmOpen;
      render();
    });

    rootEl.querySelector('#llmProvider')?.addEventListener('change', (e) => {
      state.llmProvider = e.target.value;
      if (state.llmProvider === 'ollama') {
        state.llmEndpoint = 'http://localhost:11434/v1/chat/completions';
        state.llmModel = 'qwen2.5:14b';
      } else if (state.llmProvider === 'gemini') {
        state.llmEndpoint = 'https://generativelanguage.googleapis.com/v1beta';
        state.llmModel = 'gemini-2.5-flash';
      } else {
        state.llmEndpoint = 'https://api.openai.com/v1/chat/completions';
        state.llmModel = 'gpt-4o-mini';
      }
      render();
    });
    rootEl.querySelector('#llmEndpoint')?.addEventListener('input', (e) => { state.llmEndpoint = e.target.value; });
    rootEl.querySelector('#llmModel')?.addEventListener('input', (e) => { state.llmModel = e.target.value; });
    rootEl.querySelector('#llmApiKey')?.addEventListener('input', (e) => { state.llmApiKey = e.target.value; });
    rootEl.querySelector('#llmGoal')?.addEventListener('input', (e) => { state.llmGoal = e.target.value; });

    rootEl.querySelector('#btnRunLlm')?.addEventListener('click', async () => {
      state.busy = true;
      setBanner(`Querying ${state.llmModel}...`);
      try {
        const res = await adapter.runLlmPropose({
          provider: state.llmProvider,
          endpoint: state.llmEndpoint,
          model: state.llmModel,
          api_key: state.llmApiKey || null,
          goal: state.llmGoal,
        });
        await refreshAll();
        setBanner(`LLM added ${(res.proposals || []).length} proposal(s)!`);
      } catch (err) {
        setBanner(`LLM error: ${err?.message || err}`);
      } finally {
        state.busy = false;
        render();
      }
    });

    rootEl.querySelector('#btnCopyPrompt')?.addEventListener('click', () => {
      navigator.clipboard?.writeText(buildPromptText());
      setBanner('Copied analysis prompt to clipboard.');
    });

    rootEl.querySelectorAll('.tab').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.tab = btn.dataset.tab;
        state._tabSetByUser = true;
        render();
        if (state.tab === 'explorer' && !state.browseData) {
          openFolder('');
        }
      });
    });

    rootEl.querySelectorAll('.btn-status').forEach((btn) => {
      btn.addEventListener('click', async () => {
        await adapter.updateProposalStatus(btn.dataset.id, btn.dataset.status);
        await refreshAll();
      });
    });

    rootEl.querySelectorAll('.btn-del-prop').forEach((btn) => {
      btn.addEventListener('click', async () => {
        await adapter.deleteProposal(btn.dataset.id);
        await refreshAll();
      });
    });

    rootEl.querySelector('#btnExportApproved')?.addEventListener('click', async () => {
      state.scriptText = await adapter.getScript(true);
      render();
    });
    rootEl.querySelector('#btnCopyScript')?.addEventListener('click', () => {
      navigator.clipboard?.writeText(state.scriptText);
      setBanner('Copied PowerShell script to clipboard.');
    });
    rootEl.querySelector('#btnCloseScript')?.addEventListener('click', () => {
      state.scriptText = '';
      render();
    });

    rootEl.querySelectorAll('[data-browse]').forEach((el) => {
      el.addEventListener('click', (e) => {
        e.preventDefault();
        openFolder(el.dataset.browse);
      });
    });

    rootEl.querySelector('#btnRunSearch')?.addEventListener('click', () => {
      const val = rootEl.querySelector('#searchBox')?.value || '';
      runSearch(val);
    });
    rootEl.querySelector('#btnClearSearch')?.addEventListener('click', () => {
      state.searchResult = null;
      render();
    });

    rootEl.querySelectorAll('.btn-propose-ov').forEach((btn) => {
      btn.addEventListener('click', async () => {
        const q = state.filter.toLowerCase();
        const ov = (state.data?.duplicates?.overlapping_folders || []).filter((x) => !q || JSON.stringify(x).toLowerCase().includes(q));
        const pair = ov[Number(btn.dataset.idx)];
        if (!pair) return;
        await adapter.addProposal({
          title: `Deduplicate overlapping folder (${fmtBytes(pair.shared_bytes)})`,
          tier: 'review',
          paths: [pair.dir_b],
          keep_path: pair.dir_a,
          estimated_bytes: pair.shared_bytes,
          rationale: `Shares ${pair.shared_files} exact BLAKE3 files with ${pair.dir_a}.`,
          source: 'user',
        });
        state.tab = 'proposals';
        state._tabSetByUser = true;
        await refreshAll();
        setBanner('Added deduplication proposal.');
      });
    });
  }

  render();
  return {
    setData(d) {
      state.data = d;
      if (d?.initial_tab && !state._tabSetByUser) state.tab = d.initial_tab;
      render();
    },
    setBanner,
    setScanStatus,
    refreshAll,
  };
}
