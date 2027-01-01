package org.gypaete.phone

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.view.LifecycleCameraController
import androidx.camera.view.PreviewView
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BinaryBitmap
import com.google.zxing.NotFoundException
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.util.concurrent.Executors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.gypaete.core.Pairing
import org.gypaete.core.PairingStep
import org.gypaete.core.PairingWatcher
import org.gypaete.core.Phone
import org.gypaete.core.Trouble

/** What the code of a computer begins with. */
private const val LINE = "gypaete-pair:"

/** Pairs the phone with a computer, by the code it shows. */
@Composable
fun PairPage(phone: Phone, back: () -> Unit) {
    val scope = rememberCoroutineScope()
    var step by remember { mutableStateOf<PairingStep?>(null) }
    var isJoining by remember { mutableStateOf(false) }
    var writes by rememberSaveable { mutableStateOf(false) }
    val kept = remember { arrayOfNulls<Pairing>(1) }
    // Left before its end, it is given up.
    DisposableEffect(Unit) { onDispose { kept[0]?.destroy() } }
    val join = { line: String ->
        if (!isJoining) {
            isJoining = true
            step = null
            scope.launch {
                val watcher = object : PairingWatcher {
                    override fun step(step: PairingStep) {
                        scope.launch { told(step) }
                    }

                    private fun told(said: PairingStep) {
                        step = said
                        if (said is PairingStep.Failed) isJoining = false
                    }
                }
                try {
                    kept[0]?.destroy()
                    kept[0] = withContext(Dispatchers.IO) { phone.pair(line.trim(), watcher) }
                } catch (trouble: Trouble) {
                    step = PairingStep.Failed(trouble.words())
                    isJoining = false
                }
            }
        }
    }
    Page("Pair a computer", back) {
        when (val now = step) {
            is PairingStep.Confirm -> {
                Text("${now.name} asks you to say yes", style = letters.strong, color = stone.text)
                Text(
                    now.code,
                    Modifier.fillMaxWidth(),
                    style = letters.page.copy(fontSize = 44.sp, lineHeight = 60.sp),
                    color = stone.title,
                    textAlign = TextAlign.Center,
                )
                Dim("Check that it shows these digits, and say so there.")
            }
            is PairingStep.Paired -> {
                Text("Paired with ${now.name}.", style = letters.strong, color = stone.text)
                Dim("The phone reaches it whenever Gypaete is on the screen.")
                Press("See what is there", Modifier.fillMaxWidth(), Kind.Main, onClick = back)
            }
            else -> if (isJoining) {
                Dim("Reaching the computer…")
            } else {
                if (now is PairingStep.Failed) {
                    Dim("Not paired: ${now.why}", color = stone.failed)
                }
                Dim(
                    "On the computer, open Computers and choose “Pair a phone”, or type " +
                        "gypaete pair --phone in a terminal. Then show its code to the phone.",
                )
                if (writes) ByHand(join) else Camera(join)
                Press(
                    if (writes) "Read the code" else "No camera? Paste the line",
                    Modifier.fillMaxWidth(),
                ) { writes = !writes }
            }
        }
    }
}

@Composable
private fun ByHand(join: (String) -> Unit) {
    var line by rememberSaveable { mutableStateOf("") }
    Writing(line, { line = it }, "$LINE…", maxLines = 4)
    Press("Pair", Modifier.fillMaxWidth(), Kind.Main, line.trim().startsWith(LINE)) { join(line) }
}

@Composable
private fun Camera(join: (String) -> Unit) {
    val context = LocalContext.current
    var isAllowed by remember { mutableStateOf(mayUseCamera(context)) }
    val asks = rememberLauncherForActivityResult(RequestPermission()) { isAllowed = it }
    if (!isAllowed) {
        Press("Use the camera", Modifier.fillMaxWidth(), Kind.Main) {
            asks.launch(Manifest.permission.CAMERA)
        }
        return
    }
    val owner = LocalLifecycleOwner.current
    val read by rememberUpdatedState(join)
    val reading = remember { Executors.newSingleThreadExecutor() }
    val controller = remember {
        LifecycleCameraController(context).apply {
            cameraSelector = CameraSelector.DEFAULT_BACK_CAMERA
            setEnabledUseCases(LifecycleCameraController.IMAGE_ANALYSIS)
            imageAnalysisBackpressureStrategy = ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST
        }
    }
    DisposableEffect(owner) {
        val main = context.mainExecutor
        controller.setImageAnalysisAnalyzer(reading) { image ->
            val line = image.use(::codeIn)
            if (line?.startsWith(LINE) == true) main.execute { read(line) }
        }
        controller.bindToLifecycle(owner)
        onDispose {
            controller.unbind()
            reading.shutdown()
        }
    }
    AndroidView(
        factory = { PreviewView(it).apply { this.controller = controller } },
        modifier = Modifier.fillMaxWidth().aspectRatio(1f).clip(Rounded),
    )
}

private fun mayUseCamera(context: Context): Boolean =
    context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

/** The text of the code in a picture, if there is one. */
private fun codeIn(image: ImageProxy): String? {
    val plane = image.planes[0]
    val bytes = ByteArray(plane.buffer.remaining()).also { plane.buffer.get(it) }
    val picture = PlanarYUVLuminanceSource(
        bytes, plane.rowStride, image.height, 0, 0, image.width, image.height, false,
    )
    return try {
        QRCodeReader().decode(BinaryBitmap(HybridBinarizer(picture))).text
    } catch (_: NotFoundException) {
        null
    } catch (_: ReaderException) {
        // Seen, but not whole: the next picture is soon there.
        null
    }
}
