import ArdiaDesign
import ArdiaShell
import SwiftUI

struct OnboardingStage: View {
  let model: AppModel

  @State private var controller: OnboardingController
  @State private var layers: [StepLayer]
  @GestureState private var drag: CGFloat = 0
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.colorScheme) private var colorScheme

  init(model: AppModel, settings: any OnboardingSettings, haptics: Haptics?) {
    self.model = model
    let controller = OnboardingController(model: model, settings: settings, haptics: haptics)
    _controller = State(initialValue: controller)
    _layers = State(initialValue: [StepLayer(step: controller.step, enterOffset: 0)])
  }

  var body: some View {
    ZStack {
      ForEach(layers) { layer in
        OnboardingStepView(step: layer.step, isLive: !layer.isLeaving)
          .offset(x: layer.exitOffset)
          .opacity(layer.isLeaving ? 0 : 1)
          .allowsHitTesting(!layer.isLeaving)
          .accessibilityHidden(layer.isLeaving)
          .transition(layer.isLeaving ? .identity : .asymmetric(insertion: .offset(x: layer.enterOffset).combined(with: .opacity), removal: .identity))
      }
      if controller.step != .welcome {
        stepProgress
          .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
          .padding(.top, Spacing.small)
          .transition(.opacity)
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .contentShape(.rect)
    .offset(x: reduceMotion ? 0 : drag)
    .animation(OnboardingMotion.step(reduceMotion: reduceMotion), value: drag == 0)
    .gesture(swipe)
    .background {
      SpaceGradient(look: model.spaceLook, incognito: false, dark: colorScheme == .dark)
        .animation(OnboardingMotion.step(reduceMotion: reduceMotion), value: model.spaceLook)
        .ignoresSafeArea()
    }
    .environment(controller)
    .environment(\.onboardingAccent, SpaceInk.accent(for: model.spaceLook, dark: colorScheme == .dark))
    .accessibilityAction(.escape, controller.back)
    .onAppear(perform: controller.start)
    .onChange(of: controller.step) { _, step in show(step) }
    .onChange(of: model.onboardingStep) { controller.restoreFromModel() }
    .onChange(of: model.shell.isPresenting) { _, presenting in controller.presentationChanged(isPresenting: presenting) }
  }

  private var stepProgress: some View {
    let steps = OnboardingFlow.steps(for: controller.settings.offer).filter { $0 != .welcome }
    let accent = RGBA(SpaceInk.accent(for: model.spaceLook, dark: colorScheme == .dark).fill).color
    return HStack(spacing: Spacing.tight) {
      ForEach(steps, id: \.self) { step in
        let active = step == controller.step
        Capsule()
          .fill(active ? accent : SemanticColor.supporting.color.opacity(0.28))
          .frame(width: active ? 22 : 7, height: 6)
          .animation(OnboardingMotion.step(reduceMotion: reduceMotion), value: controller.step)
      }
    }
    .accessibilityHidden(true)
  }

  private var swipe: some Gesture {
    DragGesture(minimumDistance: OnboardingMotion.swipeSlop)
      .updating($drag) { value, state, _ in
        let width = value.translation.width
        guard abs(width) > abs(value.translation.height) else { return }
        let allowed = width > 0 ? controller.canSwipeBack : controller.canSwipeForward
        state = width * (allowed ? OnboardingMotion.swipeFollow : OnboardingMotion.swipeResist)
      }
      .onEnded { value in
        let width = value.translation.width
        guard abs(width) > abs(value.translation.height) else { return }
        let reach = abs(value.predictedEndTranslation.width) > OnboardingMotion.swipeCommit || abs(width) > OnboardingMotion.swipeCommit / 2
        guard reach else { return }
        if width > 0, controller.canSwipeBack {
          controller.back()
        } else if width < 0, controller.canSwipeForward {
          controller.advance()
        }
      }
  }

  private func show(_ step: OnboardingStep) {
    let travel = OnboardingMotion.travel(forward: controller.isForward, reduceMotion: reduceMotion)
    layers.removeAll { $0.isLeaving || $0.step == step }
    let departing = Set(layers.map(\.step))
    withAnimation(OnboardingMotion.step(reduceMotion: reduceMotion)) {
      for index in layers.indices {
        layers[index].isLeaving = true
        layers[index].exitOffset = -travel
      }
      layers.append(StepLayer(step: step, enterOffset: travel))
    } completion: {
      layers.removeAll { $0.isLeaving && departing.contains($0.step) }
    }
  }
}
