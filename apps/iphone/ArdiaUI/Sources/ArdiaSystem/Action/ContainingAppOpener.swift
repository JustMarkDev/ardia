#if os(iOS)
  import ObjectiveC
  import UIKit

  public enum ContainingAppOpener {
    public static func open(_ url: URL, context: NSExtensionContext?, from responder: UIResponder) async -> Bool {
      if let context, await context.open(url) { return true }
      return await openThroughResponders(url, from: responder)
    }

    static func openThroughResponders(_ url: URL, from responder: UIResponder) async -> Bool {
      let selector = NSSelectorFromString("openURL:options:completionHandler:")
      var current: UIResponder? = responder
      while let candidate = current {
        if let application = candidate as? UIApplication, let method = class_getInstanceMethod(type(of: application), selector) {
          typealias Completion = @convention(block) (Bool) -> Void
          typealias OpenURL = @convention(c) (AnyObject, Selector, NSURL, NSDictionary, Completion?) -> Void
          let implementation = unsafeBitCast(method_getImplementation(method), to: OpenURL.self)
          return await withCheckedContinuation { continuation in
            let completion: Completion = { handed in continuation.resume(returning: handed) }
            implementation(application, selector, url as NSURL, NSDictionary(), completion)
          }
        }
        current = candidate.next
      }
      return false
    }
  }
#endif
