import ArdiaDesign

nonisolated enum DeckDemoSites {
  struct Site: Sendable {
    let url: String
    let title: String
    let ink: UInt32
  }

  static let all: [Site] = [
    Site(url: "https://www.apple.com/iphone/", title: "iPhone - Apple", ink: 0x1D1D1F),
    Site(url: "https://github.com/ardia/ardia", title: "ardia/ardia: A calmer browser", ink: 0x24292F),
    Site(url: "https://en.wikipedia.org/wiki/Liquid_crystal", title: "Liquid crystal - Wikipedia", ink: 0x3366CC),
    Site(url: "https://www.nytimes.com/section/technology", title: "Technology - The New York Times", ink: 0x121212),
    Site(url: "https://news.ycombinator.com/", title: "Hacker News", ink: 0xFF6600),
    Site(url: "https://developer.apple.com/documentation/swiftui", title: "SwiftUI | Apple Developer Documentation", ink: 0x0071E3),
    Site(url: "https://www.figma.com/files/recent", title: "Recents - Figma", ink: 0xA259FF),
    Site(url: "https://linear.app/ardia/inbox", title: "Inbox - Linear", ink: 0x5E6AD2),
    Site(url: "https://www.theverge.com/", title: "The Verge", ink: 0x5200FF),
    Site(url: "https://maps.apple.com/?q=coffee", title: "Coffee near me - Maps", ink: 0x34C759),
    Site(url: "https://www.bbc.co.uk/news", title: "Home - BBC News", ink: 0xBB1919),
    Site(url: "https://arxiv.org/list/cs.HC/recent", title: "Human-Computer Interaction - arXiv", ink: 0xB31B1B),
    Site(url: "https://www.nature.com/news", title: "Latest science news | Nature", ink: 0x006699),
    Site(url: "https://www.youtube.com/watch?v=ardia", title: "Designing a calmer browser - YouTube", ink: 0xFF0000),
    Site(url: "https://www.notion.so/ardia/roadmap", title: "Roadmap - Notion", ink: 0x37352F),
    Site(url: "https://stripe.com/docs", title: "Stripe Documentation", ink: 0x635BFF),
    Site(url: "https://www.economist.com/", title: "The Economist", ink: 0xE3120B),
    Site(url: "https://www.airbnb.com/s/lisbon", title: "Lisbon stays - Airbnb", ink: 0xFF385C),
    Site(url: "https://www.bonappetit.com/recipes", title: "Recipes | Bon Appétit", ink: 0x111111),
    Site(url: "https://www.swift.org/blog/", title: "Blog - Swift.org", ink: 0xF05138),
  ]

  static let incognito: [Site] = [
    Site(url: "https://www.google.com/search?q=gift+ideas", title: "gift ideas - Google Search", ink: 0x4285F4),
    Site(url: "https://www.amazon.com/s?k=headphones", title: "Amazon.com : headphones", ink: 0xFF9900),
    Site(url: "https://www.webmd.com/", title: "WebMD", ink: 0x0071BC),
    Site(url: "https://www.reddit.com/r/apple/", title: "r/apple", ink: 0xFF4500),
  ]
}
