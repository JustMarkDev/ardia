export type Question = { id?: string; question: string; answer: string; more?: { path: string; label: string } };

export const FAQ: Question[] = [
  {
    question: "What does it cost?",
    answer: "Nothing. Ardia is free and open source under GPL-3.0, with no subscription, no account wall, and no paid tier.",
  },
  {
    question: "Coming from Arc?",
    answer:
      "Same sidebar, same muscle memory. One-click import brings over your spaces, pinned tabs, nested folders, favorites, split views, themes, passwords, cookies, and Air Traffic Control routing rules before Arc closes on December 22, 2026.",
    more: { path: "arc/", label: "See the Arc migration guide." },
  },
  {
    question: "Does Ardia have built-in AI?",
    answer:
      "No. The base desktop browser ships with zero bundled AI and zero cloud AI bloat. When you want browser automation, plug in your own Claude Code, Codex, or terminal agent using the official ardia CLI.",
    more: { path: "cli/", label: "Explore the ardia CLI." },
  },
  {
    question: "Which platforms does Ardia run on?",
    answer:
      "Ardia runs on macOS (Apple Silicon and Intel, macOS 14 Sonoma+), Windows 10 and 11 (x64 and Arm64), Linux (x86-64 on Wayland and X11), iPhone and iPad (TestFlight), and Android (signed APK).",
    more: { path: "downloads/", label: "Download for your platform." },
  },
  {
    question: "How does Ardia compare to Dia and Helium?",
    answer:
      "Ardia combines Dia’s clean look with Arc’s vertical sidebar, one-click Arc migration, built-in uBlock Origin, and Chromium speed — launching 6.5× faster and using 33% less memory than Dia in interleaved Mac benchmarks.",
    more: { path: "vs/dia/", label: "Compare Ardia vs Dia." },
  },
  {
    id: "install",
    question: "Is it safe to open?",
    answer:
      "Yes. Ardia is built in public from open-source code on GitHub, signed and notarized by Apple on macOS, ships full uBlock Origin out of the box, and strips out Google’s background services.",
  },
  {
    question: "How does Sync work?",
    answer:
      "Sync is end-to-end encrypted through your own iCloud Drive or any folder you pick — no Ardia account and no cloud server of ours in the middle. Your spaces, tabs, extensions, and phone apps stay in sync privately.",
  },
  {
    question: "What does it collect?",
    answer:
      "Once a day, Ardia sends one anonymous version ping with no lasting ID so we know how many copies are active. Update checks log only the version, day and first-install flag. Crash reports and feature counts are on by default after first setup on desktop. They never include your sites or searches. You can turn them off in Settings › General.",
  },
  {
    question: "And this website?",
    answer: "We self-host site analytics and 30-day session replays with typed text masked, and never store IP addresses or load third-party trackers.",
  },
  { question: "Why “Ardia”?", answer: "Arc plus Dia — Arc’s sidebar workflow with Dia’s calm visual craft, on fast open-source Chromium." },
];

export const faqJsonLd = () => ({
  "@context": "https://schema.org",
  "@type": "FAQPage",
  mainEntity: FAQ.map((q) => ({ "@type": "Question", name: q.question, acceptedAnswer: { "@type": "Answer", text: q.answer } })),
});
