import { DISCORD, DMG, DMG_SIZE, MIN_MACOS, REPO, VERSION } from "./release";

const PLUGINS_REPO = "https://github.com/ardia-browser/plugins";

export const OPERATING_SYSTEMS = [
  `${MIN_MACOS} or later (Apple Silicon)`,
  "Windows 10 and 11 (x64 and Arm64)",
  "Linux (x86-64 and Arm64, Wayland and X11)",
  "iOS (TestFlight)",
  "Android (APK)",
].join(", ");

export const FEATURE_LIST = [
  "Collapsible sidebar with pinned tabs, nested folders, spaces and favorites",
  "Horizontal or vertical tabs and themes for each profile",
  "Chromium with Chrome Web Store extensions and DevTools",
  "Full uBlock Origin built in with Google background services removed",
  "One-click Arc importer for spaces, pinned tabs, folders, splits, themes, passwords, cookies and Air Traffic Control rules",
  "Optional Command Line plugin for scripts, Claude Code and Codex",
  "Split view up to three panes, Peek link previews, Little Ardia quick windows and auto Picture-in-Picture",
  "End-to-end encrypted sync through your own iCloud Drive or chosen folder",
];

export const organizationJsonLd = (home: string) => ({
  "@context": "https://schema.org",
  "@type": "Organization",
  name: "Ardia",
  url: home,
  logo: new URL("apple-touch-icon.png", home).href,
  founder: { "@type": "Person", name: "Mantra Patel" },
  sameAs: [REPO, PLUGINS_REPO, DISCORD],
});

export const softwareAppJsonLd = (home: string, description: string) => ({
  "@context": "https://schema.org",
  "@type": "SoftwareApplication",
  name: "Ardia",
  alternateName: "Ardia Browser",
  description,
  url: home,
  image: new URL("og.png", home).href,
  applicationCategory: "BrowserApplication",
  operatingSystem: OPERATING_SYSTEMS,
  softwareVersion: VERSION,
  downloadUrl: DMG,
  installUrl: new URL("downloads/", home).href,
  fileSize: DMG_SIZE,
  releaseNotes: new URL("release-notes/", home).href,
  license: "https://www.gnu.org/licenses/gpl-3.0.html",
  isAccessibleForFree: true,
  offers: {
    "@type": "Offer",
    price: "0",
    priceCurrency: "USD",
  },
  featureList: FEATURE_LIST,
  author: { "@type": "Organization", name: "Ardia", url: home },
  publisher: { "@type": "Organization", name: "Ardia", url: home },
  sameAs: [REPO, PLUGINS_REPO, DISCORD],
});

export const breadcrumbs = (home: string, ...crumbs: [name: string, url: string][]) => ({
  "@context": "https://schema.org",
  "@type": "BreadcrumbList",
  itemListElement: [["Ardia", home], ...crumbs].map(([name, item], i) => ({ "@type": "ListItem", position: i + 1, name, item })),
});

export const aboutArdiaPage = ({ home, url, title, description }: { home: string; url: string; title: string; description: string }) => ({
  "@context": "https://schema.org",
  "@type": "WebPage",
  name: title,
  description,
  url,
  isPartOf: { "@type": "WebSite", name: "Ardia", url: home },
  about: {
    "@type": "SoftwareApplication",
    name: "Ardia",
    applicationCategory: "BrowserApplication",
    operatingSystem: OPERATING_SYSTEMS,
    softwareVersion: VERSION,
    offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
    url: home,
  },
});

export const howToJsonLd = ({
  name,
  description,
  url,
  steps,
}: {
  name: string;
  description: string;
  url: string;
  steps: { name: string; text: string }[];
}) => ({
  "@context": "https://schema.org",
  "@type": "HowTo",
  name,
  description,
  url,
  step: steps.map((s, i) => ({
    "@type": "HowToStep",
    position: i + 1,
    name: s.name,
    text: s.text,
  })),
});

export const faqPageJsonLd = (items: { question: string; answer: string }[]) => ({
  "@context": "https://schema.org",
  "@type": "FAQPage",
  mainEntity: items.map((q) => ({
    "@type": "Question",
    name: q.question,
    acceptedAnswer: { "@type": "Answer", text: q.answer },
  })),
});

export const computerUseDatasetJsonLd = ({
  home,
  url,
  date,
  runs,
  taskCount,
  tasks,
  source,
  summary,
}: {
  home: string;
  url: string;
  date: string;
  runs: number;
  taskCount: number;
  tasks: string[];
  source: string;
  summary: string;
}) => {
  const org = { "@type": "Organization", name: "Ardia", url: home };
  return {
    "@context": "https://schema.org",
    "@type": "Dataset",
    name: "Browser agent token benchmarks: Ardia CLI vs Aside vs OpenCode Browse",
    description: `${summary} ${runs} cold runs across ${taskCount} local web app tasks with Claude Code (Opus 5.5) and Codex (GPT-6.1 Sol).`,
    url,
    creator: org,
    publisher: org,
    dateModified: date,
    isAccessibleForFree: true,
    license: "https://www.gnu.org/licenses/gpl-3.0.html",
    keywords: [
      "browser automation benchmark",
      "Claude Code browser CLI",
      "Codex browser CLI",
      "ardia browse",
      "ardia computer",
      "Aside",
      "OpenCode Browse",
      "agent token efficiency",
    ],
    measurementTechnique:
      "Cold runs against eight local web apps graded by server-side checkers; median total tokens across three repeats per contender",
    variableMeasured: tasks,
    isBasedOn: source,
  };
};
