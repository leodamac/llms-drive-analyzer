import {
  App,
  applyDocumentTheme,
  applyHostStyleVariables,
} from '@modelcontextprotocol/ext-apps';
import { createDriveDashboard } from './shared.js';

const root = document.getElementById('app');
const app = new App({ name: 'Drive Analyzer', version: '0.1.1' }, {});

let dashboard = null;

function applyThemeFromCtx(ctx) {
  if (!ctx) return;
  if (ctx.theme) applyDocumentTheme(ctx.theme);
  if (ctx.styles?.variables) applyHostStyleVariables(ctx.styles.variables);
}

const adapter = {
  mode: 'mcp',
  capabilities: {
    message: false,
    updateModelContext: false,
    canScan: true,
    canLlm: false,
  },
  async fetchDashboard() {
    const res = await app.callServerTool({ name: 'app_get_dashboard_data', arguments: {} });
    return res?.structuredContent || { empty: true };
  },
  async browseFolder(path) {
    const res = await app.callServerTool({ name: 'browse_folder', arguments: { path } });
    return res?.structuredContent || { subdirs: [], top_files: [] };
  },
  async searchFiles(query) {
    const res = await app.callServerTool({ name: 'search_files', arguments: { query, limit: 60 } });
    return res?.structuredContent || { folders: [], files: [] };
  },
  async updateProposalStatus(id, status) {
    await app.callServerTool({ name: 'update_proposal_status', arguments: { id, status } });
  },
  async deleteProposal(id) {
    await app.callServerTool({ name: 'delete_proposal', arguments: { id } });
  },
  async addProposal(payload) {
    await app.callServerTool({ name: 'propose_cleanup', arguments: payload });
  },
  async getScript(onlyApproved) {
    const res = await app.callServerTool({
      name: 'generate_cleanup_script',
      arguments: { only_approved: !!onlyApproved },
    });
    return res?.structuredContent?.script || res?.content?.[0]?.text || '';
  },
  async runScan(roots, onProgress) {
    const t0 = Date.now();
    const timer = setInterval(() => {
      const elapsed = (Date.now() - t0) / 1000;
      onProgress?.({
        running: true,
        phase: elapsed < 20 ? 'scanning' : 'hashing_full',
        percent: Math.min(92, 10 + elapsed * 0.4),
        elapsed_seconds: elapsed,
        files_scanned: 0,
        bytes_scanned: 0,
        hash_done: 0,
        hash_total: 0,
        hash_bytes_done: 0,
        hash_bytes_total: 0,
        message: 'Scanning drives & running 3-stage BLAKE3 deduplication via MCP...',
      });
    }, 500);
    try {
      const res = await app.callServerTool({ name: 'scan_drives', arguments: { roots } });
      return res?.structuredContent;
    } finally {
      clearInterval(timer);
    }
  },
  async askAntigravity(text) {
    await app.sendMessage({ role: 'user', content: [{ type: 'text', text }] });
  },
  async attachContext(text) {
    await app.updateModelContext({ content: [{ type: 'text', text }] });
  },
};

// Register handlers BEFORE connect() so no tool input/result is missed
app.ontoolinput = () => {
  dashboard?.setBanner('Loading Drive Analyzer...');
};

app.ontoolresult = (result) => {
  if (result?.structuredContent && dashboard) {
    dashboard.setBanner('');
    dashboard.setData(result.structuredContent);
  }
};

app.onhostcontextchanged = (ctx) => {
  applyThemeFromCtx(ctx);
};

async function boot() {
  dashboard = createDriveDashboard(root, adapter);
  try {
    await app.connect();
    const ctx = app.getHostContext();
    applyThemeFromCtx(ctx);
    const caps = app.getHostCapabilities() || {};
    adapter.capabilities.message = Boolean(caps.message);
    adapter.capabilities.updateModelContext = Boolean(caps.updateModelContext);
    // Fetch initial data in case view was opened from an entrypoint without structuredContent yet
    await dashboard.refreshAll();
  } catch (err) {
    dashboard.setBanner(`MCP App connect note: ${err?.message || err}`);
  }
}

boot();
