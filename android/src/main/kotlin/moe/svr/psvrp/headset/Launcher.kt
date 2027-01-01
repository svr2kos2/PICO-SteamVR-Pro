package moe.svr.psvrp.headset

import android.app.LocaleManager
import android.os.LocaleList
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.*
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.pico.spatial.ui.design.Text
import com.pico.spatial.ui.foundation.hover.spatialHoverEffect
import com.pico.spatial.ui.graphics.SpatialHoverStyle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.withContext
import java.net.DatagramSocket

internal val Ink = Color(0xFFF4F7FF)
internal val Muted = Color(0xFFB7C6DD)
internal val Accent = Color(0xFFA4C9FF)
private val OnAccent = Color(0xFF0B2450)
private val Tile = Color(0xFF1E2A3C)
internal val Corners = RoundedCornerShape(14.dp)

// Gaze feedback is composited by PICO OS. Register the entire hit target, not its icon/text.
internal fun Modifier.spatialTarget(enabled: Boolean = true): Modifier =
    clip(Corners).then(if (enabled) Modifier.spatialHoverEffect(SpatialHoverStyle.Highlight) else Modifier)

@Composable
internal fun Glyph(icon: Int) = Image(painterResource(icon), contentDescription = null)

@Composable
internal fun Action(
    modifier: Modifier = Modifier,
    primary: Boolean = false,
    enabled: Boolean = true,
    description: String? = null,
    onClick: () -> Unit,
    content: @Composable RowScope.(Color) -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    val fill = if (primary) Accent else Tile
    Row(
        modifier.defaultMinSize(56.dp, 56.dp)
            .alpha(if (enabled) 1f else .45f)
            .spatialTarget(enabled)
            .background(if (!pressed) fill else if (primary) Color(0xFF8CB5F4) else Color(0xFF37557A))
            .then(if (focused || pressed) Modifier.border(2.dp, Ink, Corners) else Modifier)
            .clickable(source, indication = null, enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { if (description != null) contentDescription = description }
            .padding(horizontal = 14.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) { content(if (primary) OnAccent else Ink) }
}

@Composable
internal fun Label(text: String, color: Color = Ink, modifier: Modifier = Modifier, size: Int = 17) {
    Text(text, modifier, color = color, fontSize = size.sp, fontWeight = FontWeight.Medium,
        maxLines = 1, overflow = TextOverflow.Ellipsis)
}

@Composable
internal fun Note(text: String, modifier: Modifier = Modifier, color: Color = Muted) {
    Text(text, modifier, color = color, fontSize = 16.sp, lineHeight = 24.sp)
}

@Composable
internal fun Launcher(window: MainActivity) {
    val page = window.page
    val pending = window.destination
    val home = page == Page.HOME && pending == null
    BackHandler(enabled = page != Page.HOME || pending != null) { window.goBack() }
    var host by rememberSaveable(stateSaver = TextFieldValue.Saver) { mutableStateOf(TextFieldValue()) }
    var port by rememberSaveable(stateSaver = TextFieldValue.Saver) { mutableStateOf(TextFieldValue(STREAM_PORT.toString())) }
    var refresh by remember { mutableIntStateOf(0) }
    var searching by remember { mutableStateOf(false) }
    val scroll = key(page, pending) { rememberScrollState() }
    LaunchedEffect(window.failure) { if (window.failure != null) scroll.scrollTo(0) }
    Box(Modifier.fillMaxSize().background(Color(0xFF101621)), contentAlignment = Alignment.Center) {
        Column(Modifier.widthIn(max = 668.dp).fillMaxSize().padding(horizontal = 20.dp, vertical = 12.dp)) {
            Row(Modifier.fillMaxWidth().height(56.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                if (home || pending != null) Glyph(R.drawable.ic_brand)
                else Action(description = stringResource(R.string.back), onClick = window::goBack) {
                    Glyph(R.drawable.ic_back)
                }
                Label(stringResource(if (pending == null) page.title else R.string.app_name),
                    modifier = Modifier.weight(1f).semantics { heading() }, size = 22)
                if (home) {
                    Action(onClick = { window.navigate(Page.LANGUAGE) }) {
                        Label(stringResource(R.string.language))
                    }
                    Action(description = stringResource(R.string.discover), enabled = !searching, onClick = {
                        window.failure = null
                        refresh++
                    }) { Glyph(R.drawable.ic_refresh) }
                } else if (page == Page.PRIVACY && pending == null) {
                    Action(onClick = { window.navigate(Page.OFFLINE) }) {
                        Glyph(R.drawable.ic_preview)
                        Label(stringResource(R.string.offline))
                    }
                }
            }
            Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(scroll).padding(vertical = 12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(10.dp,
                    if (page == Page.PRIVACY || page == Page.ANCHORS) Alignment.Top else Alignment.CenterVertically)) {
                window.failure?.let { Note(it, Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, Color(0xFFFFCA91)) }
                if (pending != null) Label(pending, size = 21)
                else when (page) {
                    Page.HOME -> key(refresh) {
                        Discovery(window, port.text.toIntOrNull()?.takeIf { it in 1..65535 } ?: STREAM_PORT) {
                            searching = it
                        }
                    }
                    Page.LANGUAGE -> LanguageOptions(window)
                    Page.MANUAL -> AddressPad(window, host, port, { host = it }, { port = it })
                    Page.PRIVACY -> Permissions()
                    Page.ANCHORS -> Anchors(window)
                    Page.OFFLINE -> Sample(window)
                }
            }
            if (home) Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Action(Modifier.weight(1f), onClick = { window.navigate(Page.ANCHORS) }) {
                    Glyph(R.drawable.ic_spatial)
                    Label(stringResource(R.string.spatial_anchors))
                }
                Action(Modifier.weight(1f), onClick = { window.navigate(Page.PRIVACY) }) {
                    Glyph(R.drawable.ic_shield)
                    Label(stringResource(R.string.privacy))
                }
            }
        }
    }
}

@Composable
private fun LanguageOptions(window: MainActivity) {
    val manager = requireNotNull(window.getSystemService(LocaleManager::class.java))
    val currentTag = manager.applicationLocales.let { if (it.isEmpty) null else it[0]?.language }
    val options = listOf(
        "" to stringResource(R.string.automatic), "zh-Hans" to "简体中文",
        "en" to "English", "ja" to "日本語", "ko" to "한국어",
    )
    for ((tag, label) in options) {
        val current = currentTag.orEmpty() == tag.substringBefore('-')
        Action(Modifier.fillMaxWidth().semantics { selected = current }, primary = current, onClick = {
            if (!current) manager.applicationLocales = LocaleList.forLanguageTags(tag)
        }) { Label(label, it) }
    }
}

@Composable
private fun Discovery(window: MainActivity, port: Int, onSearching: (Boolean) -> Unit) {
    val peers = remember { mutableStateListOf<String>() }
    var message by remember { mutableIntStateOf(R.string.waiting) }
    LaunchedEffect(window.active, port) {
        if (!window.active) return@LaunchedEffect
        peers.clear()
        message = R.string.waiting
        onSearching(true)
        do {
            val result = try {
                runInterruptible(Dispatchers.IO) {
                    DatagramSocket().use { socket ->
                        discover(socket, port) { ip -> launch(Dispatchers.Main) { peers.add(ip) } }
                    }
                }
                if (port == STREAM_PORT) R.string.no_pc_help else R.string.check_port
            } catch (_: java.io.IOException) {
                R.string.off_network
            }
            onSearching(false)
            message = result
            if (peers.isNotEmpty()) break
            delay(5000)
        } while (peers.isEmpty())
    }
    if (peers.isEmpty()) {
        Glyph(R.drawable.ic_discovery)
        Label(stringResource(if (message == R.string.waiting) R.string.searching else R.string.no_pc), size = 22)
        if (window.failure == null) Note(stringResource(message, port))
    } else {
        Label(stringResource(R.string.found, peers.size), modifier = Modifier.fillMaxWidth(), size = 20)
        peers.forEach { ip ->
            val address = if (port == STREAM_PORT) ip else "$ip:$port"
            Action(Modifier.fillMaxWidth().heightIn(min = 80.dp), primary = true,
                description = stringResource(R.string.connect_to, address), onClick = { window.launchStream(ip, port) }) {
                Glyph(R.drawable.ic_monitor)
                Label(address, it, Modifier.weight(1f), 24)
                Label(stringResource(R.string.connect), it)
                Glyph(R.drawable.ic_arrow)
            }
        }
        Note(stringResource(R.string.explain))
    }
    Action(onClick = { window.navigate(Page.MANUAL) }) {
        Glyph(R.drawable.ic_manual)
        Label(stringResource(R.string.manual))
    }
}

@Composable
private fun Anchors(window: MainActivity) {
    if (!window.spatialAllowed) {
        Note(stringResource(R.string.anchors_permission))
        Action(primary = true, onClick = window::requestSpatial) { Label(stringResource(R.string.allow_spatial), it) }
        return
    }
    var rows by remember { mutableStateOf<List<Pair<java.util.UUID, PreviewAnchor?>>>(emptyList()) }
    var status by remember { mutableIntStateOf(R.string.anchors_loading) }
    LaunchedEffect(window.active) {
        if (!window.active) return@LaunchedEffect
        val result = withContext(Dispatchers.IO) {
            runCatching {
                val catalog = AnchorStore.readLocal(window)
                catalog?.profiles?.keys?.map { it to catalog.previewAnchor(it) }.orEmpty()
            }.getOrNull()
        }
        rows = result.orEmpty()
        status = when {
            result == null -> R.string.anchors_error
            result.isEmpty() -> R.string.anchors_empty
            else -> R.string.anchors_help
        }
    }
    Note(stringResource(status))
    val session = window.preview
    rows.forEach { (id, anchor) ->
        val key = id.toString().let { it.take(8) + "…" + it.takeLast(4) }
        val title = anchor?.name?.ifBlank { stringResource(R.string.anchor_no_name) } ?: stringResource(R.string.anchor_invalid)
        Row(Modifier.fillMaxWidth().background(Tile, Corners).padding(12.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.weight(1f)) {
                Label(title)
                Note(when {
                    anchor == null -> key
                    anchor.stations.isEmpty() -> stringResource(R.string.anchor_no_stations, key)
                    else -> stringResource(R.string.anchor_with_stations, key, anchor.stations.size)
                })
            }
            if (session == null || session.id == id) {
                Action(primary = true, enabled = if (session == null) anchor != null else !window.exiting,
                    description = if (session == null) stringResource(R.string.preview_anchor_named, title, key) else null,
                    onClick = { if (session != null) anchorPreviews.exit(session) else window.openAnchor(id) }) {
                    Label(stringResource(if (session == null) R.string.preview_anchor else R.string.exit_anchor_preview), it)
                }
            }
        }
    }
}

@Composable
private fun Permissions() {
    Note(stringResource(R.string.data_notice), Modifier.fillMaxWidth())
    for ((title, summary, detail) in listOf(
        Triple(R.string.data_session, R.string.session_summary, R.string.data_stream),
        Triple(R.string.data_sensors, R.string.sensor_summary, R.string.data_tracking),
        Triple(R.string.data_keys, R.string.key_summary, R.string.data_input),
        Triple(R.string.data_alignment, R.string.alignment_summary, R.string.data_anchors),
    )) {
        var expanded by rememberSaveable { mutableStateOf(false) }
        val state = stringResource(if (expanded) R.string.expanded else R.string.collapsed)
        Action(Modifier.fillMaxWidth().semantics { stateDescription = state }, onClick = { expanded = !expanded }) {
            Label(stringResource(title), Accent)
            Label(stringResource(summary), modifier = Modifier.weight(1f))
            Glyph(if (expanded) R.drawable.ic_collapse else R.drawable.ic_expand)
        }
        if (expanded) {
            val requester = remember { BringIntoViewRequester() }
            Note(stringResource(detail), Modifier.fillMaxWidth().padding(horizontal = 14.dp)
                .bringIntoViewRequester(requester))
            LaunchedEffect(requester) { requester.bringIntoView() }
        }
    }
}
