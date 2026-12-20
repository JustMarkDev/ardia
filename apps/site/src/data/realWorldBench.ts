export const realWorldBench = {
  tasks: 25,
  runs: [
    {
      protocol: "MCP",
      model: "GPT-6.2 Sol High",
      results: [
        { name: "Ardia MCP", passes: 17, score: 89.6, tokens: 76900, lowerBound: false, medianSeconds: 150.3 },
        { name: "Aside MCP", passes: 12, score: 83.4, tokens: 129400, lowerBound: false, medianSeconds: 194.6 },
      ],
    },
    {
      protocol: "CLI",
      model: "Gemini 4 Neon High",
      sharedPasses: 12,
      results: [
        { name: "Ardia CLI", passes: 16, score: 79.9, tokens: 150900, lowerBound: false },
        { name: "Ego Lite", passes: 13, score: 73.7, tokens: 195600, lowerBound: true },
      ],
    },
  ],
} as const;
