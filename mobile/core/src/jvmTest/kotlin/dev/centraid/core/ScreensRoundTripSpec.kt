package dev.centraid.core

import centraid.core.v1.SettingsEvent
import centraid.core.v1.SettingsRoute
import centraid.core.v1.NavEvent
import centraid.core.v1.NavPopped
import centraid.core.v1.NavPush
import centraid.core.v1.Navigation
import centraid.core.v1.Route
import centraid.core.v1.ScreenEvent
import centraid.core.v1.TabStack
import dev.centraid.core.AbiRoundTripSpec.Companion.openRealCore
import io.kotest.core.spec.style.StringSpec
import io.kotest.matchers.shouldBe
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeout

class ScreensRoundTripSpec : StringSpec({

    "the room runtime opens the home shell room through centraid_call" {
        val core = openRealCore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            core.startReader()
            val outcome = core.call(
                centraid.core.v1.Envelope(
                    request_id = 0,
                    request = centraid.core.v1.Request(
                        room = centraid.core.v1.RoomRequest(
                            open_ = centraid.core.v1.RoomOpen(key = "home", tab = "home", root = true),
                        ),
                    ),
                ),
            )
            val answered = outcome as CoreOutcome.Answered
            val shown = answered.value.response!!.room!!.shown.single()
            shown.tab shouldBe "home"
            shown.room!!.key shouldBe "home"
            shown.room!!.kind shouldBe centraid.core.v1.RoomKind.ROOM_KIND_HOME
            val ready = checkNotNull(shown.room!!.ready) { "Home did not load" }
            val people = ready.blocks.flatMap { it.widgets?.widgets.orEmpty() }
                .single { it.widget_key == "people" }
            people.count_label shouldBe "200"
            people.glance?.figure shouldBe "200"
        } finally {
            scope.coroutineContext[kotlinx.coroutines.Job]?.cancel()
            core.close()
        }
    }

    "opening Settings returns the rendered page from Rust" {
        val core = openRealCore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            core.startReader()
            val screens = Screens(core, scope)
            screens.attach()
            (screens.start() as CoreOutcome.Answered)

            val opened = pushSettings(screens)
            screens.views.value[opened]!!.settings!!.title shouldBe "Settings"
        } finally {
            scope.coroutineContext[kotlinx.coroutines.Job]?.cancel()
            core.close()
        }
    }

    "a tap is an event; the platform work Rust asks for arrives as an effect" {
        val core = openRealCore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            core.startReader()
            val screens = Screens(core, scope)
            screens.attach()
            screens.start()
            val root = pushSettings(screens)

            screens.send(
                root,
                ScreenEvent(settings = SettingsEvent(appearance_picked = SettingsEvent.AppearancePicked(id = "dark"))),
            )
            val write = withTimeout(5_000) {
                screens.effects.first { it.instance == root && it.effect?.keychain?.value_?.utf8() == "dark" }
            }
            write.effect?.keychain?.key shouldBe "appearance"
        } finally {
            scope.coroutineContext[kotlinx.coroutines.Job]?.cancel()
            core.close()
        }
    }

    "the stack is Rust's: a push adds an entry the shell only draws, and a pop takes it off" {
        val core = openRealCore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            core.startReader()
            val screens = Screens(core, scope)
            screens.start()
            screens.navigation.value!!.tab("home").entries.size shouldBe 1
            val pushed = pushSettings(screens)
            screens.navigation.value!!.tab("home").entries.size shouldBe 2
            screens.navigate(NavEvent(popped = NavPopped(tab = "home", instance = pushed)))
            screens.navigation.value!!.tab("home").entries.size shouldBe 1
        } finally {
            scope.coroutineContext[kotlinx.coroutines.Job]?.cancel()
            core.close()
        }
    }
}) {
    private companion object {
        fun Navigation.tab(name: String): TabStack = tabs.single { it.tab == name }

        suspend fun pushSettings(screens: Screens): Long {
            screens.navigate(
                NavEvent(push = NavPush(tab = "home", route = Route(screen = "home.settings", settings = SettingsRoute()))),
            )
            return screens.navigation.value!!.tab("home").entries.last().instance
        }
    }
}
