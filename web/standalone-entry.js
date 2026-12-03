import { createDriveDashboard } from './shared.js';

const root = document.getElementById('app');

async function jsonFetch(url, opts) {
  const res = await fetch(url, opts);
  const data = await res.json();
  if (!res.ok) throw new Error(data?.error || `HTTP ${res.status}`);
  return data;
}

async function pollScanUntilDone(onProgress) {
  for (let i = 0; i < 1200; i++) {
    await new Promise((r) => setTimeout(r, 500));
    const st = await jsonFetch('/api/status');
    onProgress?.(st);
    if (!st.running) {
      if (st.last_error) throw new Error(st.last_error);
      return st;
    }
  }
  throw new Error('Scan timed out');
}

const adapter = {
  mode: 'standalone',
  capabilities: {
    message: false,
    updateModelContext: false,
    canScan: true,
    canLlm: true,
  },
  async fetchDashboard() {
    const [snap, proposals] = await Promise.all([
      jsonFetch('/api/snapshot'),
      jsonFetch('/api/proposals'),
    ]);
    return { ...snap, proposals };
  },
  async browseFolder(path) {
    return jsonFetch(`/api/browse?path=${encodeURIComponent(path || '')}`);
  },
  async searchFiles(query) {
    return jsonFetch(`/api/search?q=${encodeURIComponent(query)}`);
  },
  async updateProposalStatus(id, status) {
    return jsonFetch('/api/proposals/status', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id, status }),
    });
  },
  async deleteProposal(id) {
    return jsonFetch(`/api/proposals?id=${encodeURIComponent(id)}`, { method: 'DELETE' });
  },
  async addProposal(payload) {
    return jsonFetch('/api/proposals', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
  },
  async getScript(onlyApproved) {
    const res = await fetch(`/api/proposals/script?only_approved=${onlyApproved ? 'true' : 'false'}`);
    return res.text();
  },
  async runScan(roots, onProgress) {
    await jsonFetch('/api/scan', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ roots }),
    });
    return pollScanUntilDone(onProgress);
  },
  async runLlmPropose(req) {
    return jsonFetch('/api/llm/propose', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(req),
    });
  },
};

const dashboard = createDriveDashboard(root, adapter);

async function init() {
  await dashboard.refreshAll();
  try {
    const st = await jsonFetch('/api/status');
    if (st?.running) {
      dashboard.setScanStatus(st);
      await pollScanUntilDone(dashboard.setScanStatus);
      dashboard.setScanStatus(null);
      await dashboard.refreshAll();
      dashboard.setBanner('Scan complete.');
    }
  } catch {
    // Ignore status check error on boot
  }
}

init();
