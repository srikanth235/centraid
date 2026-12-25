package org.centraid.android.room

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import centraid.core.v1.RoomShown

/** Keeps the times on [front] moving while it is drawn and Centraid is open. */
@Composable
internal fun KeepTime(client: RoomClient, front: RoomShown?) {
    val owner = LocalLifecycleOwner.current
    val instance = front?.takeIf { it.room?.tells_time == true }?.instance
    LaunchedEffect(client, owner, instance) {
        if (instance != null) owner.repeatOnLifecycle(Lifecycle.State.STARTED) { client.keepTime(instance) }
    }
}
