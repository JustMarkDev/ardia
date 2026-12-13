import SwiftUI

extension OnboardingController {
  func binding(for key: OnboardingSettingKey) -> Binding<Bool> {
    Binding(
      get: { [settings] in settings.value(for: key) },
      set: { [weak self] value in self?.setSetting(key, to: value) }
    )
  }
}
