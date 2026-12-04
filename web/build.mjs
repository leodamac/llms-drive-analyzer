import esbuild from 'esbuild';
import fs from 'node:fs';
import path from 'node:path';

const webDir = path.resolve(import.meta.dirname);
const assetsDir = path.resolve(webDir, '..', 'assets');
fs.mkdirSync(assetsDir, { recursive: true });

const css = fs.readFileSync(path.join(webDir, 'styles.css'), 'utf8');
const iconBase64 = fs.readFileSync(path.join(assetsDir, 'icon.png')).toString('base64');

async function buildSingleHtml(entryFile, outFile, title) {
  const result = await esbuild.build({
    entryPoints: [path.join(webDir, entryFile)],
    bundle: true,
    minify: true,
    format: 'iife',
    write: false,
    platform: 'browser',
    target: ['es2020'],
  });
  const js = result.outputFiles[0].text.replace(/<\/script>/gi, '<\\/script>');
  const html = `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>${title}</title>
<link rel="icon" type="image/png" href="data:image/png;base64,${iconBase64}" />
<style>${css}</style>
</head>
<body>
<div id="app"></div>
<script>${js}</script>
</body>
</html>
`;
  fs.writeFileSync(path.join(assetsDir, outFile), html, 'utf8');
  console.log(`Built ${outFile} (${(html.length / 1024).toFixed(1)} KB)`);
}

await buildSingleHtml('mcp-entry.js', 'mcp_app.html', 'Drive Analyzer (MCP App)');
await buildSingleHtml('standalone-entry.js', 'ui.html', 'Drive Analyzer');
