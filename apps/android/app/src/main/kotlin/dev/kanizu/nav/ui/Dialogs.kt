package dev.kanizu.nav.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.i18n.Str

/** One action button inside [SnChoiceDialog]. */
data class DialogChoice(
    val id: String,
    val label: String,
    val kind: ButtonKind = ButtonKind.Soft,
    val onSelect: () -> Unit,
)

/**
 * Shape 1: Informational alert dialog with a single dismiss/OK action.
 */
@Composable
fun SnAlertDialog(
    title: String,
    body: String?,
    lang: Lang,
    dismissLabel: String = Str.dialogOk.get(lang),
    onDismiss: () -> Unit,
    tag: String = "dialog.alert",
) {
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Column(
            Modifier
                .testTag(tag)
                .padding(horizontal = SnSpace.s4)
                .widthIn(max = 360.dp)
                .fillMaxWidth()
                .clip(RoundedCornerShape(SnRadius.lg))
                .background(SnColor.paper)
                .padding(SnSpace.s5),
            verticalArrangement = Arrangement.spacedBy(SnSpace.s3),
        ) {
            Text(title, style = SnText.headline, color = SnColor.ink, modifier = Modifier.semantics { heading() })
            if (!body.isNullOrBlank()) {
                Text(body, style = SnText.callout, color = SnColor.ink2)
            }
            SnButton(dismissLabel, ButtonKind.Primary, Modifier.fillMaxWidth(), onClick = onDismiss)
        }
    }
}

/**
 * Shape 2: Confirmation dialog with Cancel + primary or destructive action.
 */
@Composable
fun SnConfirmDialog(
    title: String,
    body: String?,
    confirmLabel: String,
    lang: Lang,
    cancelLabel: String = Str.cancel.get(lang),
    destructive: Boolean = false,
    onConfirm: () -> Unit,
    onCancel: () -> Unit,
    tag: String = "dialog.confirm",
) {
    Dialog(onDismissRequest = onCancel, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Column(
            Modifier
                .testTag(tag)
                .padding(horizontal = SnSpace.s4)
                .widthIn(max = 360.dp)
                .fillMaxWidth()
                .clip(RoundedCornerShape(SnRadius.lg))
                .background(SnColor.paper)
                .padding(SnSpace.s5),
            verticalArrangement = Arrangement.spacedBy(SnSpace.s3),
        ) {
            Text(title, style = SnText.headline, color = SnColor.ink, modifier = Modifier.semantics { heading() })
            if (!body.isNullOrBlank()) {
                Text(body, style = SnText.callout, color = SnColor.ink2)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                SnButton(cancelLabel, ButtonKind.Soft, Modifier.weight(1f), onClick = onCancel)
                SnButton(
                    confirmLabel,
                    if (destructive) ButtonKind.Danger else ButtonKind.Primary,
                    Modifier.weight(1f),
                    onClick = onConfirm,
                )
            }
        }
    }
}

/**
 * Shape 3: Action-choice dialog with stacked choice actions + Cancel.
 * Used for No-position locate ("Pick where I am" / Cancel) and fare-gate disambiguation
 * ("Inside gates" / "Outside gates" / Cancel).
 */
@Composable
fun SnChoiceDialog(
    title: String,
    body: String?,
    choices: List<DialogChoice>,
    lang: Lang,
    cancelLabel: String = Str.cancel.get(lang),
    onCancel: () -> Unit,
    tag: String = "dialog.choice",
) {
    Dialog(onDismissRequest = onCancel, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Column(
            Modifier
                .testTag(tag)
                .padding(horizontal = SnSpace.s4)
                .widthIn(max = 360.dp)
                .fillMaxWidth()
                .clip(RoundedCornerShape(SnRadius.lg))
                .background(SnColor.paper)
                .padding(SnSpace.s5),
            verticalArrangement = Arrangement.spacedBy(SnSpace.s3),
        ) {
            Text(title, style = SnText.headline, color = SnColor.ink, modifier = Modifier.semantics { heading() })
            if (!body.isNullOrBlank()) {
                Text(body, style = SnText.callout, color = SnColor.ink2)
            }
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                for (choice in choices) {
                    SnButton(
                        choice.label,
                        choice.kind,
                        Modifier.fillMaxWidth().testTag(choice.id),
                        onClick = choice.onSelect,
                    )
                }
                SnButton(cancelLabel, ButtonKind.Soft, Modifier.fillMaxWidth(), onClick = onCancel)
            }
        }
    }
}

/**
 * Clean translucent blocking loading overlay shown while a station package is loading or switching
 * so taps cannot race an incomplete load.
 */
@Composable
fun LoadingOverlay(text: String, modifier: Modifier = Modifier) {
    Box(
        modifier
            .fillMaxSize()
            .testTag("loading.overlay")
            .background(SnColor.dim)
            .pointerInput(Unit) {
                awaitPointerEventScope {
                    while (true) {
                        val event = awaitPointerEvent(PointerEventPass.Initial)
                        for (change in event.changes) change.consume()
                    }
                }
            }
            .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
        contentAlignment = Alignment.Center,
    ) {
        Row(
            Modifier
                .material(RoundedCornerShape(SnRadius.md))
                .padding(horizontal = SnSpace.s5, vertical = SnSpace.s4),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
        ) {
            CircularProgressIndicator(Modifier.size(20.dp), color = SnColor.brand, strokeWidth = 2.5.dp, trackColor = Color.Transparent)
            Text(text, style = SnText.callout, color = SnColor.ink)
        }
    }
}
