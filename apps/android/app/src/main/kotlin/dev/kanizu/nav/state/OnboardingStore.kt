package dev.kanizu.nav.state

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/** Persisted preference keys for first-run terms consent and onboarding tutorial. */
object OnboardingPrefsKeys {
    const val PREFS_NAME = "kanizu_onboarding_prefs"
    const val TERMS_ACCEPTED = "kanizu_terms_accepted_v1"
    const val TUTORIAL_SEEN = "kanizu_tutorial_seen_v1"
}

/** Local persistence backing first-run consent and tutorial state across relaunches. */
interface OnboardingPrefsStore {
    fun getTermsAccepted(): Boolean
    fun setTermsAccepted(accepted: Boolean)
    fun getTutorialSeen(): Boolean
    fun setTutorialSeen(seen: Boolean)
}

/** SharedPreferences-backed implementation for production and on-device runs. */
class SharedPrefsOnboardingStore(context: Context) : OnboardingPrefsStore {
    private val prefs = context.getSharedPreferences(OnboardingPrefsKeys.PREFS_NAME, Context.MODE_PRIVATE)

    override fun getTermsAccepted(): Boolean = prefs.getBoolean(OnboardingPrefsKeys.TERMS_ACCEPTED, false)

    override fun setTermsAccepted(accepted: Boolean) {
        prefs.edit().putBoolean(OnboardingPrefsKeys.TERMS_ACCEPTED, accepted).apply()
    }

    override fun getTutorialSeen(): Boolean = prefs.getBoolean(OnboardingPrefsKeys.TUTORIAL_SEEN, false)

    override fun setTutorialSeen(seen: Boolean) {
        prefs.edit().putBoolean(OnboardingPrefsKeys.TUTORIAL_SEEN, seen).apply()
    }
}

/** Pure JVM in-memory store for unit tests and previews. */
class InMemoryOnboardingStore(
    private var termsAccepted: Boolean = false,
    private var tutorialSeen: Boolean = false,
) : OnboardingPrefsStore {
    override fun getTermsAccepted(): Boolean = termsAccepted
    override fun setTermsAccepted(accepted: Boolean) {
        termsAccepted = accepted
    }

    override fun getTutorialSeen(): Boolean = tutorialSeen
    override fun setTutorialSeen(seen: Boolean) {
        tutorialSeen = seen
    }
}

data class OnboardingState(
    val termsAccepted: Boolean,
    val tutorialSeen: Boolean,
    val tutorialOpen: Boolean,
)

/**
 * Coordinates first-run terms consent, one-time post-consent tutorial presentation,
 * and on-demand "How to Use" replay from the menu.
 */
class OnboardingCoordinator(private val prefs: OnboardingPrefsStore) {
    private val _state: MutableStateFlow<OnboardingState>

    init {
        val accepted = prefs.getTermsAccepted()
        val seen = prefs.getTutorialSeen()
        _state = MutableStateFlow(
            OnboardingState(
                termsAccepted = accepted,
                tutorialSeen = seen,
                tutorialOpen = accepted && !seen,
            ),
        )
    }

    val state: StateFlow<OnboardingState> = _state.asStateFlow()

    fun acceptTerms() {
        prefs.setTermsAccepted(true)
        _state.update { current ->
            current.copy(
                termsAccepted = true,
                tutorialOpen = !current.tutorialSeen,
            )
        }
    }

    fun completeTutorial() {
        prefs.setTutorialSeen(true)
        _state.update { current ->
            current.copy(
                tutorialSeen = true,
                tutorialOpen = false,
            )
        }
    }

    fun openTutorial() {
        _state.update { current -> current.copy(tutorialOpen = true) }
    }
}
