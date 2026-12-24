// Documentation size budget, allowlist, index membership, link/anchor, and
// repo hygiene gate.
//
// Keeps docs concise and trustworthy: record durable decisions, invariants, and
// runbooks here, and link to canonical code/CI instead of mirroring it. Raising
// a budget or widening an allowlist should be a deliberate PR decision.
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';

export const BUDGETS = {
  docsTotalKb: 130,
  docsFileKb: 12,
  docsFileCount: 22,
  rootFileKb: {
    'AGENTS.md': 6,
    'CONTRIBUTING.md': 4,
    'README.md': 16,
    'README.ru.md': 26,
    'SECURITY.md': 3,
    'SUPPORT.md': 3,
  },
  siteReadmeKb: 8,
  templateFileKb: 4,
  auxiliaryFileKb: 4,
};

const AUXILIARY_MD = new Set([
  'desktop/src-tauri/resources/spelling/SOURCES.md',
  'scripts/dependency-audit/README.md',
]);

const FORBIDDEN_CONFIG_DIRS = new Set([
  '.claude',
  '.cursor',
  '.kilo',
  '.superpowers',
  '.windsurf',
]);

const IGNORED_DIRS = new Set([
  '.git',
  '.scratch',
  '.worktrees',
  'dist',
  'node_modules',
  'spike',
  'target',
  'test-results',
  'tools',
  'worktrees',
]);

export function headingSlug(raw) {
  return raw
    .trim()
    .replace(/`([^`]*)`/g, '$1')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .trim()
    .replace(/ /g, '-');
}

// Preserve line numbers and paragraph breaks while hiding fenced examples.
function proseLines(markdown) {
  let fence;
  return markdown.split(/\r?\n/).map(line => {
    const marker = line.match(/^\s*(`{3,}|~{3,})(.*)$/);
    if (fence) {
      if (marker && marker[1].startsWith(fence) && !marker[2].trim()) fence = undefined;
      return '';
    }
    if (!marker) return line;
    fence = marker[1];
    return '';
  });
}

export function extractAnchors(markdown) {
  const anchors = new Set();
  const counts = new Map();
  for (const line of proseLines(markdown)) {
    const match = line.match(/^#{1,6}\s+(.+?)\s*#*\s*$/);
    if (!match) continue;
    const base = headingSlug(match[1]);
    if (!base) continue;
    const seen = counts.get(base) ?? 0;
    counts.set(base, seen + 1);
    anchors.add(seen === 0 ? base : `${base}-${seen}`);
  }
  return anchors;
}

export function extractLinks(markdown) {
  const links = [];
  const lines = proseLines(markdown);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    // Strip inline code spans so example markdown syntax is ignored.
    const clean = line.replace(/`[^`]*`/g, '');
    const add = target => {
      if (target && !/^(?:https?:|mailto:|tel:|data:|\/\/)/i.test(target)) {
        links.push({ target, line: i + 1 });
      }
    };
    const re = /!?\[[^\]]*\]\(([^)]+)\)/g;
    for (const match of clean.matchAll(re)) {
      const rawTarget = match[1].trim().replace(/^<|>$/g, '').split(/\s+/)[0];
      add(rawTarget);
    }
    for (const [tag] of clean.matchAll(/<(?:img|source)\b[^>]*>/gi)) {
      for (const [, attr, , value] of tag.matchAll(/\s(src|srcset)\s*=\s*(["'])(.*?)\2/gi)) {
        if (attr.toLowerCase() === 'src') add(value.trim());
        else for (const candidate of value.split(',')) add(candidate.trim().split(/\s+/)[0]);
      }
    }
  }
  return links;
}

function listFiles(root, gitArgs, filter) {
  if (existsSync(join(root, '.git'))) {
    try {
      const out = execFileSync('git', ['ls-files', '-z', ...gitArgs], {
        cwd: root,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      return out
        .split('\0')
        .map((p) => p.replaceAll('\\', '/'))
        .filter((p) => p && existsSync(join(root, p)) && (!filter || filter(p)))
        .sort();
    } catch {
      // Fall through to filesystem walk outside git repos.
    }
  }
  const found = [];
  function walk(dir) {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const full = join(dir, entry.name);
      if (entry.isDirectory()) {
        if (!IGNORED_DIRS.has(entry.name)) walk(full);
      } else {
        const rel = relative(root, full).replaceAll('\\', '/');
        if (!filter || filter(rel)) found.push(rel);
      }
    }
  }
  walk(root);
  return found.sort();
}

function hasForbiddenConfigDir(relPath) {
  return relPath.split('/').slice(0, -1).some((segment) => FORBIDDEN_CONFIG_DIRS.has(segment));
}

const LEGACY_UTIL_FILES = new Set([
  'desktop/src-tauri/src/windows_util.rs',
  'desktop/src-tauri/src/windows/win_util.rs',
]);

const GENERIC_UTIL_NAME = /(^|[-_.])(utils?|helpers?)(\.|$)/i;
const PINNED_ACTION_RE =
  /^ *-? *uses:\s*(\.\/|[A-Za-z0-9._-]+\/[A-Za-z0-9._/-]+@[0-9a-f]{40}\s+#\s*\S)/;

function findHardWrappedProse(markdown) {
  const lines = proseLines(markdown);
  const hits = [];
  let inFrontmatter = false;
  const isProse = (line) => {
    const trimmed = line.trim();
    if (!trimmed) return false;
    if (/^(#{1,6}\s|[-*+]\s|\d+\.(?:\s|$)|>|\||<!--|---|```|~~~|<[a-zA-Z/!]|!?\[)/.test(trimmed)) {
      return false;
    }
    if (/^\s{2,}/.test(line)) return false;
    return true;
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (i === 0 && line.trim() === '---') {
      inFrontmatter = true;
      continue;
    }
    if (inFrontmatter) {
      if (line.trim() === '---') inFrontmatter = false;
      continue;
    }
    if (i > 0 && isProse(lines[i - 1]) && isProse(line) && !/(\\|  )$/.test(lines[i - 1])) {
      hits.push(i + 1);
    }
  }
  return hits;
}

export function checkDocs(root, budgets = BUDGETS) {
  const errors = [];
  const mdFiles = listFiles(
    root,
    ['--cached', '--others', '--exclude-standard', '--', '*.md'],
    (p) => p.endsWith('.md'),
  );
  const trackedForbidden = listFiles(root, ['--cached'], hasForbiddenConfigDir);
  for (const leaked of trackedForbidden) {
    errors.push(`${leaked}: local agent/IDE config files must not be committed`);
  }

  // Enforce pinned GitHub Actions (40-char SHA + version comment) across workflows and actions.
  const workflowFiles = listFiles(
    root,
    ['--cached', '--others', '--exclude-standard', '--', '.github/workflows/*.yml', '.github/workflows/*.yaml', '.github/actions/**/*.yml', '.github/actions/**/*.yaml'],
    (p) => (p.startsWith('.github/workflows/') || p.startsWith('.github/actions/')) && /\.ya?ml$/.test(p),
  );
  for (const wf of workflowFiles) {
    const lines = readFileSync(join(root, wf), 'utf8').split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      if (/^ *-? *uses:/.test(lines[i]) && !PINNED_ACTION_RE.test(lines[i])) {
        errors.push(`${wf}:${i + 1}: external GitHub Action must be pinned to a 40-char commit SHA with a trailing version comment`);
      }
    }
  }

  // Enforce domain module naming across frontend and Rust sources.
  const sourceFiles = listFiles(
    root,
    ['--cached', '--others', '--exclude-standard', '--', 'desktop/src', 'desktop/src-tauri/src'],
    (p) => (p.startsWith('desktop/src/') || p.startsWith('desktop/src-tauri/src/')) && /\.(?:ts|tsx|rs)$/.test(p) && !/\.test\.tsx?$/.test(p),
  );
  for (const src of sourceFiles) {
    const base = src.split('/').pop() ?? src;
    if (GENERIC_UTIL_NAME.test(base) && !LEGACY_UTIL_FILES.has(src)) {
      errors.push(`${src}: name modules for domain responsibility rather than generic utils/helpers`);
    }
  }

  // Keep Python runtime files out of the application tree (only scripts/ and tests/ui/ are allowed).
  const trackedPy = listFiles(
    root,
    ['--cached', '--', '*.py'],
    (p) => p.endsWith('.py'),
  );
  for (const py of trackedPy) {
    if (!py.startsWith('scripts/') && !py.startsWith('tests/ui/')) {
      errors.push(`${py}: Python runtime files are not allowed outside scripts/ and tests/ui/`);
    }
  }

  const contentCache = new Map();
  const anchorCache = new Map();

  function readMd(relPath) {
    if (!contentCache.has(relPath)) {
      contentCache.set(relPath, readFileSync(join(root, relPath), 'utf8'));
    }
    return contentCache.get(relPath);
  }

  function anchorsOf(relPath) {
    if (!anchorCache.has(relPath)) {
      anchorCache.set(relPath, extractAnchors(readMd(relPath)));
    }
    return anchorCache.get(relPath);
  }

  function checkSize(file, maxKb) {
    const bytes = statSync(join(root, file)).size;
    const kb = bytes / 1000;
    if (kb > maxKb) {
      errors.push(`${file}: ${kb.toFixed(1)} kB exceeds budget of ${maxKb} kB`);
    }
    return bytes;
  }

  // 1. Classify every markdown file and enforce location allowlist + size budgets.
  const docsFiles = [];
  let docsTotalBytes = 0;

  for (const file of mdFiles) {
    if (file.startsWith('docs/')) {
      if (file.slice(5).includes('/')) {
        errors.push(`${file}: nested markdown under docs/ is not allowed; keep docs flat and indexed in docs/README.md`);
      } else {
        docsFiles.push(file);
        docsTotalBytes += checkSize(file, budgets.docsFileKb);
      }
    } else if (!file.includes('/')) {
      if (file in budgets.rootFileKb) {
        checkSize(file, budgets.rootFileKb[file]);
      } else {
        errors.push(`${file}: unexpected root markdown file; place durable docs in docs/ and index them in docs/README.md`);
      }
    } else if (file === 'site/README.md') {
      checkSize(file, budgets.siteReadmeKb);
    } else if (file.startsWith('site/')) {
      errors.push(`${file}: keep site documentation consolidated in site/README.md`);
    } else if (file.startsWith('.github/')) {
      checkSize(file, budgets.templateFileKb);
    } else if (AUXILIARY_MD.has(file)) {
      checkSize(file, budgets.auxiliaryFileKb);
    } else {
      errors.push(`${file}: unexpected markdown file outside docs/; move durable docs to docs/ or update scripts/check-docs.mjs`);
    }
  }

  const docsTotalKb = docsTotalBytes / 1000;
  if (docsTotalKb > budgets.docsTotalKb) {
    errors.push(`docs/: total ${docsTotalKb.toFixed(1)} kB exceeds budget of ${budgets.docsTotalKb} kB`);
  }
  if (docsFiles.length > budgets.docsFileCount) {
    errors.push(`docs/: ${docsFiles.length} markdown files exceed limit of ${budgets.docsFileCount}`);
  }

  // 2. Every docs/*.md file must be indexed in docs/README.md.
  if (docsFiles.length && !docsFiles.includes('docs/README.md')) {
    errors.push('docs/README.md: missing documentation index');
  } else if (docsFiles.length) {
    const indexed = new Set();
    for (const { target } of extractLinks(readMd('docs/README.md'))) {
      const pathPart = target.split('#')[0].split('?')[0];
      if (!pathPart) continue;
      const resolved = relative(root, resolve(root, 'docs', pathPart)).replaceAll('\\', '/');
      indexed.add(resolved);
    }
    for (const file of docsFiles) {
      if (file === 'docs/README.md') continue;
      if (!indexed.has(file)) {
        errors.push(`${file}: not linked from docs/README.md (add to index or delete orphan doc)`);
      }
    }
  }

  // 3. Local link, heading anchor, and single-line prose paragraph verification across all markdown files.
  for (const file of mdFiles) {
    const content = readMd(file);
    for (const line of findHardWrappedProse(content)) {
      errors.push(`${file}:${line}: prose paragraphs must stay on a single source line (separate topics with a blank line)`);
    }
    const dir = dirname(join(root, file));
    for (const { target, line } of extractLinks(content)) {
      const [rawPath, rawAnchor] = target.split('#');
      const pathPart = rawPath.split('?')[0];
      const targetAbs = pathPart ? resolve(dir, pathPart) : join(root, file);
      if (!existsSync(targetAbs)) {
        errors.push(`${file}:${line}: broken link target '${target}'`);
        continue;
      }
      if (rawAnchor && targetAbs.endsWith('.md')) {
        const targetRel = relative(root, targetAbs).replaceAll('\\', '/');
        const anchor = decodeURIComponent(rawAnchor).toLowerCase();
        if (!anchorsOf(targetRel).has(anchor)) {
          errors.push(`${file}:${line}: missing heading anchor '#${rawAnchor}' in ${targetRel}`);
        }
      }
    }
  }

  return {
    ok: errors.length === 0,
    errors,
    stats: {
      totalFiles: mdFiles.length,
      docsFiles: docsFiles.length,
      docsTotalKb,
    },
  };
}

if (import.meta.main) {
  const result = checkDocs(process.cwd());
  const { docsFiles, docsTotalKb, totalFiles } = result.stats;
  if (!result.ok) {
    for (const err of result.errors) console.error(`✗ ${err}`);
    console.error(
      '\nDocumentation check failed. Compress prose, link to canonical code instead of mirroring it, or remove orphan/stray files. ' +
        'Only raise a budget in scripts/check-docs.mjs with an explicit rationale.',
    );
    process.exit(1);
  }
  console.log(
    `✓ docs: ${docsTotalKb.toFixed(1)} kB / ${BUDGETS.docsTotalKb} kB (${docsFiles}/${BUDGETS.docsFileCount} files in docs/, ${totalFiles} total .md checked)`,
  );
}
