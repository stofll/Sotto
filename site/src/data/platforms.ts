export const platforms = {
  windows: { name: 'Windows', label: 'Windows x64', formats: '.exe / .zip', assets: ['setup'] },
  macos: { name: 'macOS', label: 'macOS · Apple Silicon', formats: '.dmg', assets: ['dmg'] },
  linux: { name: 'Linux', label: 'Linux x86_64 · glibc', formats: '.deb / AppImage', assets: ['deb', 'appimage'] },
} as const;

export type Platform = keyof typeof platforms;

export const filenames = (version: string) => ({
  setup: `Sotto-v${version}-windows-x64-setup.exe`,
  portable: `Sotto-v${version}-windows-x64-portable.zip`,
  dmg: `Sotto_${version}_aarch64.dmg`,
  deb: `Sotto_${version}_amd64.deb`,
  appimage: `Sotto_${version}_amd64.AppImage`,
});

export const platformLabels = Object.values(platforms).map(({ label }) => label);
export const platformNames = (locale: 'en' | 'ru') =>
  new Intl.ListFormat(locale).format(Object.values(platforms).map(({ name }) => name));
