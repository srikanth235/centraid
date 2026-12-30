package org.centraid.android.autofill

import android.content.Context
import android.content.IntentSender
import android.os.Build
import android.service.autofill.Dataset
import android.service.autofill.FillResponse
import android.service.autofill.SaveInfo
import android.view.View
import android.view.autofill.AutofillId
import android.view.autofill.AutofillValue
import android.widget.RemoteViews
import androidx.annotation.RequiresApi
import centraid.core.v1.LockerFillBox
import centraid.core.v1.LockerFillSuggestion
import centraid.core.v1.ShellFillLogin
import org.centraid.android.R

/**
 * WHERE LOCKER IS OFFERED: Android's own list under the box, and nowhere else. It says "Locker" and the
 * place, because nothing in Locker is read before the owner check.
 */
@RequiresApi(Build.VERSION_CODES.O)
internal object Suggestions {
    fun offer(
        context: Context,
        page: LoginPage,
        said: LockerFillSuggestion,
        open: (all: Boolean) -> IntentSender,
    ): FillResponse? {
        val boxes = page.fillable.mapNotNull { it.box.id }
        val passwords = page.boxes.filter { it.kind == LockerFillBox.LOCKER_FILL_BOX_PASSWORD }.mapNotNull { it.box.id }
        if (boxes.isEmpty() && passwords.isEmpty()) return null
        val answer = FillResponse.Builder()
        if (boxes.isNotEmpty()) {
            answer.addDataset(row(context, boxes, said.title, said.subtitle, open(false)))
            answer.addDataset(row(context, boxes, said.all_label, "", open(true)))
        }
        if (passwords.isNotEmpty()) answer.setSaveInfo(offerToKeep(page, passwords))
        return answer.build()
    }

    /** The login, in the boxes it was asked for. */
    fun filled(context: Context, boxes: List<FillBox>, login: ShellFillLogin): Dataset? {
        val filled = boxes.mapNotNull { box ->
            when (box.kind) {
                LockerFillBox.LOCKER_FILL_BOX_USERNAME -> login.username
                LockerFillBox.LOCKER_FILL_BOX_PASSWORD -> login.password
                LockerFillBox.LOCKER_FILL_BOX_CODE -> login.code
                LockerFillBox.LOCKER_FILL_BOX_UNSPECIFIED -> ""
            }.takeIf(String::isNotEmpty)?.let { box.id to it }
        }
        if (filled.isEmpty()) return null
        return dataset(context, "", "").apply {
            filled.forEach { (id, value) -> set(id, AutofillValue.forText(value)) }
        }.build()
    }

    private fun row(context: Context, boxes: List<AutofillId>, title: String, detail: String, open: IntentSender) =
        dataset(context, title, detail).apply {
            boxes.forEach { set(it, null) }
            setAuthentication(open)
        }.build()

    @Suppress("DEPRECATION")
    private fun dataset(context: Context, title: String, detail: String) = Dataset.Builder(look(context, title, detail))

    @Suppress("DEPRECATION")
    private fun Dataset.Builder.set(id: AutofillId, value: AutofillValue?) {
        setValue(id, value)
    }

    private fun look(context: Context, title: String, detail: String) =
        RemoteViews(context.packageName, R.layout.autofill_dataset_item).apply {
            setTextViewText(R.id.autofill_title, title)
            setTextViewText(R.id.autofill_subtitle, detail)
            setViewVisibility(R.id.autofill_subtitle, if (detail.isEmpty()) View.GONE else View.VISIBLE)
        }

    private fun offerToKeep(page: LoginPage, passwords: List<AutofillId>): SaveInfo {
        val names = page.boxes.filter { it.kind == LockerFillBox.LOCKER_FILL_BOX_USERNAME }.mapNotNull { it.box.id }
        val kind = SaveInfo.SAVE_DATA_TYPE_PASSWORD or
            if (names.isEmpty()) 0 else SaveInfo.SAVE_DATA_TYPE_USERNAME
        return SaveInfo.Builder(kind, passwords.toTypedArray())
            .apply { if (names.isNotEmpty()) setOptionalIds(names.toTypedArray()) }
            .setFlags(SaveInfo.FLAG_SAVE_ON_ALL_VIEWS_INVISIBLE)
            .build()
    }
}
