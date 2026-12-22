package com.ardia.mobile

internal fun validUnicode(text: String): String {
    var repaired: StringBuilder? = null
    var index = 0
    while (index < text.length) {
        val char = text[index]
        if (char.isHighSurrogate() && index + 1 < text.length && text[index + 1].isLowSurrogate()) {
            index += 2
            continue
        }
        if (char.isSurrogate()) {
            val copy = repaired ?: StringBuilder(text).also { repaired = it }
            copy.setCharAt(index, '\uFFFD')
        }
        index += 1
    }
    return repaired?.toString() ?: text
}
