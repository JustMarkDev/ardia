package com.ardia.design

import androidx.compose.ui.graphics.vector.ImageVector

internal val extraAirplane by lazy {
    symbol("airplane") {
        fill { svg("M21 16v-2l-8-5V3.5a1.5 1.5 0 0 0-3 0V9l-8 5v2l8-2.5V19l-2 1.5V22l3.5-1 3.5 1v-1.5L13 19v-5.5l8 2.5Z") }
    }
}
internal val extraKeyFill by lazy {
    symbol("key.fill") {
        stroke(1.9f) { circle(7.5f, 12f, 3.8f); line(11.3f, 12f, 20.5f, 12f); line(17f, 12f, 17f, 15.5f); line(20f, 12f, 20f, 15f) }
    }
}
internal val extraGearshapeFill by lazy {
    symbol("gearshape.fill") {
        stroke(1.8f) { polygon(*SymbolGeometry.gear(12f, 12f, 9.6f, 7.6f, 8)); circle(12f, 12f, 3.1f) }
    }
}
internal val extraCircleLefthalfFilled by lazy {
    symbol("circle.lefthalf.filled") {
        stroke(1.8f) { circle(12f, 12f, 9f) }
        fill { svg("M12 3a9 9 0 0 0 0 18Z") }
    }
}
internal val extraSquareFillOnSquareFill by lazy {
    symbol("square.fill.on.square.fill") {
        fill { roundRect(4f, 4f, 11f, 11f, 2.4f) }
        stroke(1.9f) { roundRect(9f, 9f, 11f, 11f, 2.4f) }
    }
}
internal val extraStopCircleFill by lazy {
    symbol("stop.circle.fill") {
        fill(evenOdd = true) { circle(12f, 12f, 9.5f); roundRect(8.5f, 8.5f, 7f, 7f, 1.4f) }
    }
}
internal val extraArrowTriangle2Circlepath by lazy {
    symbol("arrow.triangle.2.circlepath") {
        stroke(1.9f) { svg("M19.5 12a7.5 7.5 0 0 1-12.8 5.3M4.5 12a7.5 7.5 0 0 1 12.8-5.3") }
    }
}
internal val extraCamera by lazy {
    symbol("camera") {
        stroke(1.8f) { roundRect(3f, 6.5f, 18f, 13f, 2.8f); circle(12f, 13f, 3.4f) }
    }
}
internal val extraPrinter by lazy {
    symbol("printer") {
        stroke(1.8f) { roundRect(4f, 9f, 16f, 8f, 2f); roundRect(7f, 4f, 10f, 5f, 1f); roundRect(7f, 14f, 10f, 6f, 1f) }
    }
}
internal val extraTranslate by lazy {
    symbol("translate") {
        stroke(1.8f) { line(4f, 7f, 13f, 7f); line(8.5f, 4.5f, 8.5f, 7f); line(13.5f, 19f, 17f, 10.5f); line(20.5f, 19f, 17f, 10.5f); line(14.8f, 16.2f, 19.2f, 16.2f) }
    }
}
internal val extraAppsIphoneBadgePlus by lazy {
    symbol("apps.iphone.badge.plus") {
        stroke(1.8f) { roundRect(6f, 3f, 12f, 18f, 2.6f); line(12f, 9f, 12f, 15f); line(9f, 12f, 15f, 12f) }
    }
}
internal val extraDesktopcomputer by lazy {
    symbol("desktopcomputer") {
        stroke(1.8f) { roundRect(3f, 4.5f, 18f, 12f, 2.2f); line(12f, 16.5f, 12f, 19.5f); line(8f, 19.5f, 16f, 19.5f) }
    }
}
internal val extraEye by lazy {
    symbol("eye") {
        stroke(1.8f) { svg("M2.5 12S6.2 6.5 12 6.5 21.5 12 21.5 12 17.8 17.5 12 17.5 2.5 12 2.5 12Z"); circle(12f, 12f, 2.6f) }
    }
}

internal val extraSymbolsByName: Map<String, () -> ImageVector> = mapOf(
    "airplane" to { extraAirplane },
    "key.fill" to { extraKeyFill },
    "gearshape.fill" to { extraGearshapeFill },
    "circle.lefthalf.filled" to { extraCircleLefthalfFilled },
    "square.fill.on.square.fill" to { extraSquareFillOnSquareFill },
    "stop.circle.fill" to { extraStopCircleFill },
    "arrow.triangle.2.circlepath" to { extraArrowTriangle2Circlepath },
    "camera" to { extraCamera },
    "printer" to { extraPrinter },
    "translate" to { extraTranslate },
    "apps.iphone.badge.plus" to { extraAppsIphoneBadgePlus },
    "desktopcomputer" to { extraDesktopcomputer },
    "eye" to { extraEye },
)
