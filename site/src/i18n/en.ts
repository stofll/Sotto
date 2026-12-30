import { platformLabels, platformNames } from '../data/platforms';
import type { Dictionary } from './types';

const systems = platformNames('en');
const supported = platformLabels.join(', ');

export const en: Dictionary = {
  meta: {
    locale: 'en',
    htmlLang: 'en',
    title: `Sotto: offline voice typing for ${systems}`,
    description:
      `Free, open-source voice typing for ${systems}. Speech is recognized on your computer without the internet, and you can paste the result into your app.`,
    ogTitle: 'Sotto — Speak. Get more done.',
    ogDescription: 'Free, open-source desktop dictation. Local by default.',
    ogImageAlt: 'The name Sotto above the headline “Speak. Get more done.”',
  },

  nav: {
    home: 'Sotto home',
    main: 'Main navigation',
    mobile: 'Mobile navigation',
    features: 'Features',
    models: 'Models',
    faq: 'FAQ',
    start: 'Start',
    download: 'Download',
    openMenu: 'Open navigation',
    darkTheme: 'Dark theme',
    closeMenu: 'Close navigation',
    footerNav: 'Footer navigation',
    language: 'Language',
    skipToContent: 'Skip to content',
    noscript: 'Interactive previews need JavaScript. Downloads and documentation still work.',
  },

  hero: {
    titleLine1: 'Speak.',
    titleLine2: 'Get more done.',
    subtitle:
      'Sotto turns speech into text right where you’re writing.',
    download: 'Download free',
    downloadFor: { windows: 'Download for Windows', macos: 'Download for macOS', linux: 'Download for Linux' },
    mobileNote: `Sotto runs on computers with ${systems}.`,
    meta: `${systems}, open source, MIT`,
    version: 'Version {version}',
    demo: {
      app: 'Messenger',
      menus: ['File', 'Edit', 'View', 'Window', 'Help'],
      clock: '2:53 PM',
      date: '10/8/2026',
      menuClock: 'Thu Oct 8 2:53 PM',
      search: 'Search',
      chats: [
        ['Max Orlov', 'Are you joining the call at 3?', '2:52 PM'],
        ['Product team', 'Anna: mockups are in the folder', '2:40 PM', 3],
        ['Anna Sokolova', 'Thanks, got the report', '1:15 PM'],
        ['Design review', 'You: let’s do Thursday', '12:02 PM'],
        ['Lena', 'Weekend photos', 'Yesterday'],
      ],
      status: 'last seen just now',
      today: 'Today',
      messages: [
        { text: 'Hi! What time is the call today?', time: '2:20 PM' },
        { text: 'The call moves to 3 PM, same link', time: '2:31 PM', mine: true },
        { text: 'OK. Are you joining the call at 3?', time: '2:52 PM' },
        { text: 'And send me the notes afterwards, please', time: '2:52 PM' },
      ],
      placeholder: 'Message',
      spoken: 'um running ten minutes late start without me I’ll send the notes after',
      pasted: 'Running ten minutes late, start without me. I’ll send the notes after.',
      steps: [
        'Put the cursor in a field and press the hotkey.',
        'Speak naturally. Streaming models show a live draft.',
        'Press it again: Sotto cleans the text and pastes it.',
      ],
      stepCount: 'Step {n} of {total}',
      processing: 'Processing',
      inserted: '{n} characters inserted',
      tune: {
        label: 'Overlay style',
        auto: 'In turn',
        looks: { pill: 'Pill', glow: 'Glow', caps: 'Captions', scope: 'Oscilloscope', mini: 'Mini', bead: 'Bead', term: 'Terminal' },
        textLabel: 'When the words show',
        textHint: 'Streaming models show the words while you speak',
        streaming: 'While speaking',
        after: 'After',
        paletteLabel: 'Colour',
        palettes: { graphite: 'Graphite', copper: 'Copper', lagoon: 'Lagoon', violet: 'Purple' },
        note: 'Each dictation in the demo shows another overlay style. Pick one to keep it.',
      },
    },
  },

  apps: {
    title: 'Works wherever you type',
    text: 'Sotto pastes into the field with the cursor: a messenger, mail, a document, a code editor or a browser. There are no plugins or integrations to set up.',
  },

  cleanup: {
    eyebrow: 'Cleanup',
    title: 'Say it as it comes. Get it clean.',
    text: 'Dictionaries fix terms and names, your rules replace words, and the ums and uhs disappear. All on your computer, no LLM involved.',
    replay: 'Play again',
    beforeLabel: 'Recognised',
    afterLabel: 'Pasted',
    sample: [
      ['uh ', '', 'tic'], ['c', 'C', 'finish'], 'ommit this to ', ['git hub', 'GitHub', 'term'], ' and open a ',
      ['pull request', 'PR', 'rule'], ' so ', ['claude code', 'Claude Code', 'term'], ' can review it', ['', '.', 'finish'],
    ],
    rows: {
      term: ['Dictionaries', 'GitHub, Claude Code'],
      rule: ['Your replacements', 'pull request → PR'],
      tic: ['Filler sounds', 'uh, um'],
      finish: ['Finishing', 'capital and full stop'],
    },
  },

  features: {
    eyebrow: 'Features',
    title: 'What Sotto does on your computer',
    listLabel: 'Sotto features',
    items: {
      voice: { name: 'Voice', text: 'Press the hotkey and speak. Streaming models can show a draft in the overlay.' },
      cleanup: { name: 'Cleanup', text: 'Dictionaries, your replacements and no more ums. All on your computer, without an LLM.' },
      models: { name: 'Models', text: 'Pick a local model for your language. Size and languages are visible before you download.' },
      profile: { name: 'LLM', text: 'A profile with your own prompt: a cloud model, or a local one in Ollama or LM Studio.' },
      history: { name: 'History', text: 'Search saved dictations on your computer, copy them or process them again.' },
      file: { name: 'File', text: 'Open a recording and a local model turns it into text. It is not added to history.' },
    },
    draft: 'the meeting moves to Thursday at three',
    models: { title: 'Speech models' },
    profile: {
      name: 'Local Ollama',
      model: 'llama3.1',
      address: 'http://localhost:11434/v1',
      prompt: 'Add punctuation and split long text into paragraphs. Do not add anything of your own.',
    },
    history: {
      title: 'History',
      entries: [
        ['Running ten minutes late, start without me.', '2:53 PM'],
        ['Hi Anna, sending the Q3 report.', '1:10 PM'],
        ['Add a retry to the upload function and cover it with a test.', '11:42 AM'],
      ],
    },
    file: {
      title: 'Transcribe an audio file',
      name: 'interview.m4a',
      done: 'done',
      result: 'At first we only needed fast input for notes during calls. Cloud services were ruled out by our data requirements, so everything had to run locally.',
      note: 'Stays in the panel: not added to history or pasted into a window.',
    },
  },

  models: {
    eyebrow: 'Models',
    title: 'A model for your language and your machine',
    description:
      'Russian, multiple languages or words as you speak. Pick a model and download it once.',
    filterLabel: 'Filter models',
    allModels: 'All models · {total}',
    filters: { all: 'All', ru: 'Русский', en: 'English', cjk: '中文, 日本語, 한국어' },
    streamingOnly: 'Streaming only',
    count: '{shown} of {total}',
    empty: 'No models match these filters.',
    streaming: 'streaming',
    punctuation: 'punctuation',
    packNote: '{count} separate language packs. Size shown for the first download, including shared files.',
    note: 'Sizes are estimates from the app catalog. See',
    providers: {
      title: 'Engines and providers',
      local: 'Recognition on your computer',
      llm: 'LLM formatting, optional',
      cloud: 'Cloud recognition, optional',
      compatible: 'OpenAI-compatible endpoints',
    },
  },

  privacy: {
    link: 'Privacy summary',
  },

  start: {
    title: 'Three steps to your first phrase',
    steps: [
      { title: 'Download', text: 'Choose the installer or portable ZIP for Windows, the .dmg for Mac, or the .deb or AppImage for Linux.' },
      { title: 'Pick a model', text: 'Open Models and download one: GigaAM v3 for Russian, Whisper or Parakeet TDT v3 for many languages.' },
      { title: 'Say something', text: 'Put the cursor in a text field. Press the hotkey, speak, then press it again to stop and insert the text. In push-to-talk mode, hold the key while speaking and release it to finish.' },
    ],
    linuxGuide: 'Linux setup and permissions',
    note: 'Windows or macOS may warn on first launch because the builds lack a publisher certificate.',
  },

  faq: {
    eyebrow: 'Questions',
    title: 'What people ask about Sotto',
    factsLabel: 'Sotto in brief',
    facts: [
      ['Platforms', supported],
      ['Price', 'Free, no subscription or account'],
      ['License', 'Open source, MIT'],
      ['Recognition', 'On your computer, with whisper.cpp, sherpa-onnx and TinyASR'],
      ['Models', '{total} in the built-in catalog'],
      ['Cloud', 'Cloud recognition and LLM formatting, if you want them'],
    ],
    items: [
      {
        id: 'offline',
        question: 'Does Sotto work without the internet?',
        answer: 'Yes. Download a local model once to dictate offline. Update checks and telemetry use the network when available. Cloud recognition and cloud text formatting are optional.',
      },
      {
        id: 'price',
        question: 'How much does Sotto cost?',
        answer: 'Nothing. Sotto is free and open source under the MIT license, with no subscription, no account and no per-minute limits.',
      },
      {
        id: 'platforms',
        question: 'Which systems does it run on?',
        answer: `${supported}. Linux supports X11 and Wayland. On Wayland, shortcuts and automatic paste depend on desktop permissions. Whisper requires AVX2, FMA and F16C on Windows and Linux. Intel Macs are unsupported.`,
      },
      {
        id: 'languages',
        question: 'Which languages does it recognize?',
        answer: 'For Russian try GigaAM v3 or Zipformer. GigaAM v4 also recognizes English. GigaAM Multilingual v2 covers 21 languages, Nemotron 3.5 covers 28, Qwen3 ASR covers 30 and multilingual Whisper covers about 100. TinyASR offers 38 language packs. For less common languages, check Omnilingual 300M (1,600+). The catalog lists languages for each model.',
      },
      {
        id: 'hardware',
        question: 'Do I need a powerful graphics card?',
        answer: 'No. All local models run on CPU. Whisper can also use Vulkan on Windows or Metal on Apple Silicon.',
      },
      {
        id: 'privacy',
        question: 'Where does my voice go?',
        answer: 'Local recognition keeps audio on your computer. If you choose cloud recognition, the provider receives audio. A cloud LLM receives text only if you enable it. Product telemetry is on by default and excludes audio and transcripts. Turn it off in Settings → Advanced → Telemetry.',
      },
      {
        id: 'audio-files',
        question: 'Can I transcribe an audio file offline?',
        answer: 'Yes. Download and select a local model, then open an audio file in Sotto to get its transcript. File transcription stays separate from dictation history and does not paste text into the active window. Cloud recognition is optional and must be configured separately.',
      },
      {
        id: 'comparison',
        question: 'How is Sotto different from built-in voice typing?',
        answer: 'You choose the recognition model and it runs on your computer. Sotto starts dictation with your own hotkey, keeps a local history, transcribes audio files, applies your replacements for names and terms, and can hand the text to an LLM for punctuation and formatting.',
      },
    ],
  },

  final: { title: 'Say the first word' },

  footer: {
    docs: 'Docs',
    privacy: 'Privacy',
  },

  dialog: {
    eyebrow: 'Setup',
    closeAria: 'Close download details',
    setup: {
      windows: {
        title: 'Sotto for Windows',
        description: 'Choose the x64 .exe installer from the latest GitHub release. A portable ZIP is also available.',
        steps: [
          'Run the x64 .exe installer, or unpack the portable ZIP.',
          'If “Windows protected your PC” appears: More info → Run anyway.',
          'Allow microphone access when prompted.',
          'Download a model, select it, and set your dictation shortcut.',
        ],
      },
      macos: {
        title: 'Sotto for macOS',
        description: 'Choose the Apple Silicon .dmg from the latest GitHub release.',
        steps: [
          'Open the .dmg and drag Sotto into Applications.',
          'If macOS will not open Sotto: System Settings → Privacy & Security → Open Anyway.',
          'Grant microphone and Accessibility permissions when prompted.',
          'Download a model, select it, and set your dictation shortcut.',
        ],
      },
      linux: {
        title: 'Sotto for Linux',
        description: 'For x86_64 desktops with glibc. Choose one package.',
        steps: [
          'Install the .deb on Debian or Ubuntu, or make the AppImage executable and run it.',
          'Choose a microphone, download a model and set a shortcut.',
          'On Wayland, allow shortcuts and automatic paste when prompted. If unavailable, paste manually from History.',
        ],
      },
    },
    notice: 'Check the file against SHA256SUMS.txt from the same release.',
    noticeLink: 'Read the verification and first-launch guide.',
    openRelease: 'Open GitHub release',
    direct: {
      dmg: 'Download .dmg for Apple Silicon',
      setup: 'Download .exe for Windows x64',
      deb: 'Download .deb',
      appimage: 'Download AppImage',
    },
    hostedOnGitHub: 'Official downloads are hosted on GitHub.',
    checking: 'Checking for the latest official installer…',
    resolved: '{version}, official release asset on GitHub',
    choosePlatform: 'Choose the installer for your platform on the GitHub release page.',
    lookupFailed: 'Direct-link lookup unavailable. The GitHub release page still works.',
    allReleases: 'All releases and other installation options',
  },

  notFound: {
    title: 'This page isn’t here',
    lede: 'The link may be out of date, or the address may have a typo in it. Everything about Sotto lives on the home page.',
    backHome: 'Back to the home page',
    readDocs: 'Read the documentation',
    reportIssue: 'Report a broken link',
    caption: 'That’s all we could make out.',
    markAlt: 'Error 404',
  },
};
