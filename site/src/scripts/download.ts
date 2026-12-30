import { filenames, platforms, type Platform } from '../data/platforms';
import { format, type Behaviour, type Runtime } from './runtime';

interface ReleaseAsset {
  name?: unknown;
  browser_download_url?: unknown;
}

interface Release {
  tag_name?: unknown;
  assets: ReleaseAsset[];
}

interface Config {
  api: string;
  assetPrefix: string;
  releases: string;
}

/**
 * Platform-aware download dialog. The GitHub API is contacted only after an
 * explicit click, and every path falls back to the real release page.
 */
export const initDownload = (runtime: Runtime, config: Config): Behaviour => {
  const { query, all, signal, text, later, clear, strings } = runtime;
  const s = strings.dialog;

  const dialog = query<HTMLDialogElement>('[data-download-dialog]');
  const actions = query('[data-download-actions]');
  const status = query('[data-download-resolution]');
  const installSteps = query('[data-install-steps]');

  let downloadAbort: AbortController | null = null;
  let cachedRelease: Release | null = null;
  let sequence = 0;
  let returnFocus: HTMLElement | null = null;

  const button = (href: string, label: string) => {
    const link = document.createElement('a');
    link.className = 'button button-primary dialog-download';
    link.dataset.downloadTarget = '';
    link.href = href;
    link.textContent = label;
    return link;
  };

  const resolve = async (platform: Platform, current: number) => {
    downloadAbort?.abort();
    const controller = new AbortController();
    downloadAbort = controller;
    const timeout = later(() => controller.abort(), 7000);

    try {
      let release = cachedRelease;
      if (!release) {
        const response = await fetch(config.api, {
          signal: controller.signal,
          headers: { Accept: 'application/vnd.github+json' },
          credentials: 'omit',
          referrerPolicy: 'no-referrer',
        });
        if (!response.ok) throw new Error(`GitHub returned ${response.status}`);

        const data: unknown = await response.json();
        if (!data || typeof data !== 'object' || !('assets' in data) || !Array.isArray(data.assets)) {
          throw new Error('Unrecognized release response');
        }
        if (signal.aborted || current !== sequence || controller.signal.aborted) return;
        release = data as Release;
        cachedRelease = release;
      }

      if (signal.aborted || current !== sequence || !dialog?.open) return;

      const links = [];
      const tag = release.tag_name;
      if (typeof tag === 'string' && /^v\d+\.\d+\.\d+$/.test(tag)) {
        const names = filenames(tag.slice(1));
        for (const kind of platforms[platform].assets) {
          const name = names[kind];
          const url = `${config.assetPrefix}${tag}/${name}`;
          if (release.assets.some((asset) => asset?.name === name && asset.browser_download_url === url)) {
            links.push(button(url, s.direct[kind]));
          }
        }
      }
      if (links.length) {
        actions?.replaceChildren(...links);
        text(status, format(s.resolved, { version: String(tag) }));
      } else {
        text(status, s.choosePlatform);
      }
    } catch {
      if (!signal.aborted && current === sequence && dialog?.open) text(status, s.lookupFailed);
    } finally {
      clear(timeout);
    }
  };

  all<HTMLAnchorElement>('[data-download]').forEach((link) =>
    link.addEventListener(
      'click',
      (event) => {
        if (
          event.ctrlKey || event.metaKey || event.shiftKey || event.altKey ||
          event.button !== 0 || !dialog || typeof dialog.showModal !== 'function'
        ) {
          return;
        }

        const platform = link.dataset.download as Platform | undefined;
        if (!platform || !Object.hasOwn(platforms, platform)) return;
        event.preventDefault();
        returnFocus = link;
        sequence += 1;

        const { title, description, steps } = s.setup[platform];
        text(query('#download-dialog-heading'), title);
        text(query('[data-download-description]'), description);
        installSteps?.replaceChildren(
          ...steps.map((step) => {
            const item = document.createElement('li');
            item.textContent = step;
            return item;
          }),
        );

        actions?.replaceChildren(button(config.releases, s.openRelease));
        text(status, s.checking);
        if (!dialog.open) dialog.showModal();
        document.body.classList.add('dialog-open');
        void resolve(platform, sequence);
      },
      { signal },
    ),
  );

  query('[data-dialog-close]')?.addEventListener('click', () => dialog?.close(), { signal });

  dialog?.addEventListener(
    'click',
    (event) => {
      const rect = dialog.getBoundingClientRect();
      if (
        event.target === dialog &&
        (event.clientX < rect.left || event.clientX > rect.right ||
          event.clientY < rect.top || event.clientY > rect.bottom)
      ) {
        dialog.close();
      }
    },
    { signal },
  );

  dialog?.addEventListener(
    'close',
    () => {
      downloadAbort?.abort();
      document.body.classList.remove('dialog-open');
      returnFocus?.focus({ preventScroll: true });
    },
    { signal },
  );

  return {
    destroy: () => {
      downloadAbort?.abort();
      if (dialog?.open) dialog.close();
      document.body.classList.remove('dialog-open');
    },
  };
};
