import CoreGraphics

nonisolated struct StepLayer: Identifiable, Hashable, Sendable {
  let step: OnboardingStep
  let enterOffset: CGFloat
  var exitOffset: CGFloat = 0
  var isLeaving = false

  var id: OnboardingStep { step }
}
