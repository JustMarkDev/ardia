export type Question = { id?: string; question: string; answer: string; more?: { path: string; label: string } };

export const FAQ: Question[] = [
  {
    question: "Is Ardia free?",
    answer: "Yes. Ardia is open source under GPL-3.0. You don’t need an Ardia account or subscription to browse.",
  },
  {
    question: "What can I bring over from Arc?",
    answer: "Choose the spaces you want to import. Ardia keeps their pinned tabs, nested folders, favorites, split views, themes and link rules. On Mac, you can also import saved passwords and cookies.",
    more: { path: "arc/", label: "See how to switch from Arc." },
  },
  {
    question: "Does Ardia include AI?",
    answer: "The desktop browser has no built-in AI. If you want to automate a task, install the Command Line plugin and connect your own tools. The mobile apps offer optional on-device features.",
    more: { path: "cli/", label: "Explore the ardia CLI." },
  },
  {
    question: "Which platforms does Ardia run on?",
    answer:
      "Ardia runs on macOS (Apple Silicon and Intel, macOS 14 Sonoma+), Windows 10 and 11 (x64 and Arm64), Linux (x86-64 and Arm64, on Wayland and X11), iPhone and iPad (TestFlight), and Android (signed APK).",
    more: { path: "downloads/", label: "Download for your platform." },
  },
  {
    question: "How does Ardia compare with Dia and Helium?",
    answer: "Ardia shares Helium’s Chromium privacy patches and includes uBlock Origin. You can put tabs at the top or in a sidebar, group them in folders and open up to three pages together. Our Mac benchmarks compare all three browsers.",
    more: { path: "vs/dia/", label: "Compare Ardia and Dia." },
  },
  {
    id: "install",
    question: "Which build should I install?",
    answer: "For everyday use on Apple silicon, choose the stable Mac download. Open the disk image and drag Ardia into Applications. Nightly builds let you try changes before the next stable release and may have bugs.",
  },
  {
    question: "Do I need an account to sync?",
    answer: "No. Ardia encrypts your data end to end and syncs it through iCloud Drive or a folder you choose. You control where the synced files live.",
  },
  {
    question: "What does it collect?",
    answer:
      "Once a day, Ardia sends one anonymous version ping with no lasting ID so we know how many copies are active. Update checks log only the version, day and first-install flag. Crash reports and feature counts are on by default after first setup on desktop. They never include your sites or searches. You can turn them off in Settings › General.",
  },
  {
    question: "What does this website collect?",
    answer: "We host our own analytics and keep session replays for 30 days. We mask typed text and never store IP addresses or load third-party trackers.",
  },
  { question: "Where does the name come from?", answer: "Ardia combines Arc and Dia, the two browsers that inspired the original sidebar and window design." },
];

export const faqJsonLd = () => ({
  "@context": "https://schema.org",
  "@type": "FAQPage",
  mainEntity: FAQ.map((q) => ({ "@type": "Question", name: q.question, acceptedAnswer: { "@type": "Answer", text: q.answer } })),
});
