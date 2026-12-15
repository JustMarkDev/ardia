package com.ardia.android.browse

import android.content.Context
import android.content.SharedPreferences
import com.ardia.mobile.LinkRule
import com.ardia.mobile.LinkRuleCondition
import com.ardia.mobile.linkRuleProblem
import com.ardia.mobile.matchAirTrafficRule
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

enum class LinkConditionKind(val wire: String, val label: String) {
    Any("any", "Any Link"),
    Site("site", "Site"),
    Pattern("pattern", "Pattern"),
    Contains("contains", "Contains"),
    Equals("equals", "Equals"),
    ;

    val needsText: Boolean get() = this != Any

    fun condition(text: String): LinkRuleCondition = when (this) {
        Any -> LinkRuleCondition.Any
        Site -> LinkRuleCondition.Site(text.trim())
        Pattern -> LinkRuleCondition.Pattern(text.trim())
        Contains -> LinkRuleCondition.Contains(text)
        Equals -> LinkRuleCondition.Equals(text.trim())
    }

    companion object {
        fun of(wire: String?): LinkConditionKind? = entries.firstOrNull { it.wire == wire }

        fun of(condition: LinkRuleCondition): LinkConditionKind = when (condition) {
            is LinkRuleCondition.Site -> Site
            is LinkRuleCondition.Pattern -> Pattern
            is LinkRuleCondition.Contains -> Contains
            is LinkRuleCondition.Equals -> Equals
            else -> Any
        }

        fun textOf(condition: LinkRuleCondition): String = when (condition) {
            is LinkRuleCondition.Site -> condition.host
            is LinkRuleCondition.Pattern -> condition.pattern
            is LinkRuleCondition.Contains -> condition.text
            is LinkRuleCondition.Equals -> condition.text
            else -> ""
        }
    }
}

data class AirTrafficRule(
    val id: String,
    val enabled: Boolean,
    val condition: LinkRuleCondition,
    val spaceId: String?,
    val incognito: Boolean,
) {
    val hasTarget: Boolean get() = incognito || !spaceId.isNullOrBlank()

    val route: AirTrafficRoute? get() = when {
        incognito -> AirTrafficRoute.Incognito
        !spaceId.isNullOrBlank() -> AirTrafficRoute.Space(spaceId)
        else -> null
    }

    fun linkRule(): LinkRule = LinkRule(id = id, enabled = enabled && hasTarget, condition = condition)
}

sealed interface AirTrafficRoute {
    data object Incognito : AirTrafficRoute
    data class Space(val spaceId: String) : AirTrafficRoute
}

object AirTrafficRules {
    const val MOST_RULES = 100
    const val TARGET_MISSING = "Choose where matching links open."

    fun problem(condition: LinkRuleCondition): String? = linkRuleProblem(condition)

    fun problem(rule: AirTrafficRule): String? = problem(rule.condition) ?: TARGET_MISSING.takeUnless { rule.hasTarget }

    fun route(rules: List<AirTrafficRule>, href: String): AirTrafficRoute? {
        val usable = rules.take(MOST_RULES)
        if (usable.none { it.enabled && it.hasTarget }) return null
        val id = runCatching { matchAirTrafficRule(usable.map(AirTrafficRule::linkRule), href) }.getOrNull() ?: return null
        return usable.firstOrNull { it.id == id }?.route
    }

    fun encode(rules: List<AirTrafficRule>): String = JSONArray().apply {
        rules.take(MOST_RULES).forEach { rule ->
            put(
                JSONObject()
                    .put("id", rule.id)
                    .put("enabled", rule.enabled)
                    .put("kind", LinkConditionKind.of(rule.condition).wire)
                    .put("text", LinkConditionKind.textOf(rule.condition))
                    .put("spaceId", rule.spaceId ?: JSONObject.NULL)
                    .put("incognito", rule.incognito),
            )
        }
    }.toString()

    fun decode(text: String?): List<AirTrafficRule> {
        if (text.isNullOrBlank()) return emptyList()
        val array = runCatching { JSONArray(text) }.getOrNull() ?: return emptyList()
        val seen = HashSet<String>()
        return (0 until array.length()).mapNotNull { index ->
            val item = array.optJSONObject(index) ?: return@mapNotNull null
            val id = item.optString("id").takeIf { it.isNotBlank() && seen.add(it) } ?: return@mapNotNull null
            val kind = LinkConditionKind.of(item.optString("kind")) ?: return@mapNotNull null
            AirTrafficRule(
                id = id,
                enabled = item.optBoolean("enabled", true),
                condition = kind.condition(item.optString("text")),
                spaceId = item.optString("spaceId").takeIf { !item.isNull("spaceId") && it.isNotBlank() },
                incognito = item.optBoolean("incognito", false),
            )
        }.take(MOST_RULES)
    }
}

class AirTrafficStore(
    private val preferences: SharedPreferences,
    private val newId: () -> String = { UUID.randomUUID().toString() },
) {
    private val rulesState = MutableStateFlow(AirTrafficRules.decode(preferences.getString(KEY, null)))
    val rules: StateFlow<List<AirTrafficRule>> = rulesState.asStateFlow()

    val isFull: Boolean get() = rulesState.value.size >= AirTrafficRules.MOST_RULES

    fun route(href: String): AirTrafficRoute? = AirTrafficRules.route(rulesState.value, href)

    fun add(condition: LinkRuleCondition, spaceId: String?, incognito: Boolean): AirTrafficRule? {
        if (isFull) return null
        val rule = AirTrafficRule(newId(), enabled = true, condition = condition, spaceId = spaceId.takeUnless { incognito }, incognito = incognito)
        if (AirTrafficRules.problem(rule) != null) return null
        save(rulesState.value + rule)
        return rule
    }

    fun update(rule: AirTrafficRule): Boolean {
        val current = rulesState.value
        if (current.none { it.id == rule.id } || AirTrafficRules.problem(rule) != null) return false
        save(current.map { if (it.id == rule.id) rule.copy(spaceId = rule.spaceId.takeUnless { rule.incognito }) else it })
        return true
    }

    fun setEnabled(id: String, enabled: Boolean) {
        save(rulesState.value.map { if (it.id == id) it.copy(enabled = enabled) else it })
    }

    fun delete(id: String) {
        save(rulesState.value.filterNot { it.id == id })
    }

    private fun save(rules: List<AirTrafficRule>) {
        val kept = rules.take(AirTrafficRules.MOST_RULES)
        rulesState.value = kept
        preferences.edit().putString(KEY, AirTrafficRules.encode(kept)).apply()
    }

    companion object {
        const val PREFERENCES = "ardia-air-traffic"
        const val KEY = "rules"

        fun live(context: Context): AirTrafficStore =
            AirTrafficStore((context.applicationContext ?: context).getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE))
    }
}
