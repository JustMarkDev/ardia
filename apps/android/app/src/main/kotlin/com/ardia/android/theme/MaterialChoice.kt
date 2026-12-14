package com.ardia.android.theme

import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue

fun materialYouOn(values: Map<SettingKey, SettingValue>): Boolean =
    (values[SettingKey.MATERIAL_YOU] as? SettingValue.Bool)?.v1 == true ||
        (values[SettingKey.INTERFACE_STYLE] as? SettingValue.Text)?.v1 != "classic"
