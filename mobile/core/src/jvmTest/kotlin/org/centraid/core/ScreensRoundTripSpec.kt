package org.centraid.core

import centraid.core.v1.TransferEvent
import centraid.core.v1.TransferRoute
import centraid.core.v1.NavEvent
import centraid.core.v1.NavPopped
import centraid.core.v1.NavPush
import centraid.core.v1.Navigation
import centraid.core.v1.Route
import centraid.core.v1.ScreenEvent
import centraid.core.v1.TabStack
import org.centraid.core.AbiRoundTripSpec.Companion.openRealCore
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

    "opening a page returns it rendered from Rust" {
        val core = openRealCore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            val screens = Screens(core, scope)
            screens.attach()
            core.startReader()
            (screens.start() as CoreOutcome.Answered)

            val opened = pushExport(screens)
            screens.views.value[opened]!!.transfer!!.title shouldBe "Export everything"
        } finally {
            scope.coroutineContext[kotlinx.coroutines.Job]?.cancel()
            core.close()
        }
    }

    "a tap is an event; the platform work Rust asks for arrives as an effect" {
        val core = openRealCore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            val screens = Screens(core, scope)
            screens.attach()
            core.startReader()
            screens.start()
            val root = pushExport(screens)

            screens.send(root, ScreenEvent(transfer = TransferEvent()))
            val asked = withTimeout(5_000) {
                screens.effects.first { it.instance == root && it.effect?.owner_check != null }
            }
            asked.effect?.owner_check?.reason?.isNotEmpty() shouldBe true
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
            val pushed = pushExport(screens)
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

        suspend fun pushExport(screens: Screens): Long {
            screens.navigate(
                NavEvent(push = NavPush(tab = "home", route = Route(screen = "home.export", transfer = TransferRoute()))),
            )
            return screens.navigation.value!!.tab("home").entries.last().instance
        }
    }
}
