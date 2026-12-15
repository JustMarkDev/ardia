package com.ardia.android.browse

object SwipeLine {
    fun <T> frozen(live: List<T>, frozen: List<String>?, id: (T) -> String): List<T> {
        if (frozen == null) return live
        val byId = live.associateBy(id)
        val kept = frozen.mapNotNull { byId[it] }
        val known = kept.map(id).toSet()
        return kept + live.filter { id(it) !in known }
    }
}
