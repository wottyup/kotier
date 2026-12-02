package com.easytier.ui.pages

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.ClickableText
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.foundation.layout.height
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.easytier.BuildConfig
import com.easytier.service.SettingsRepository
import com.easytier.service.UpdateChecker
import com.easytier.service.UpdateInfo
import com.easytier.ui.components.AppDialog
import com.easytier.ui.components.AppIcon
import com.easytier.ui.components.AppIcons
import com.easytier.ui.components.CompactTopBar
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsPage(onNavigateToLog: (() -> Unit)? = null) {
    val repo = LocalSettingsRepository.current
    val themeListener = LocalThemeChangeListener.current
    var followSystem by remember { mutableStateOf(repo.followSystemTheme) }
    var darkMode by remember { mutableStateOf(repo.darkMode) }
    var logLevel by remember { mutableStateOf(repo.logLevel) }
    var showClearDialog by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var updateInfo by remember { mutableStateOf<UpdateInfo?>(null) }
    var showUpdateDialog by remember { mutableStateOf(false) }
    var isCheckingUpdate by remember { mutableStateOf(false) }
    var isDownloading by remember { mutableStateOf(false) }
    var downloadProgress by remember { mutableIntStateOf(0) }
    val updateNotesScrollState = rememberScrollState()
    var updateNotesViewportHeightPx by remember { mutableIntStateOf(0) }
    val updateDialogHeight = (LocalConfiguration.current.screenHeightDp - 32)
        .coerceIn(280, 720)
        .dp

    if (showClearDialog) {
        AppDialog(
            title = "清除所有数据",
            onDismissRequest = { showClearDialog = false },
            confirmText = "清除",
            destructive = true,
            onConfirm = {
                repo.clearAll()
                followSystem = true; darkMode = false; logLevel = "info"
                // 通知主题变化
                themeListener.onThemeChanged(true, false)
                showClearDialog = false
            }
        ) {
            Text(
                "这将清除所有配置、服务器收藏和设置。此操作不可撤销。",
                fontSize = 13.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
        }
    }

    // 更新对话框
    if (showUpdateDialog && updateInfo != null) {
        val info = updateInfo!!
        val openDownloadUrl = {
            try {
                val intent = Intent(Intent.ACTION_VIEW, Uri.parse(info.downloadUrl))
                context.startActivity(intent)
            } catch (e: Exception) {
                Toast.makeText(context, "无法打开浏览器下载链接", Toast.LENGTH_LONG).show()
            }
        }
        val copyDownloadUrl = {
            val clipboard = context.getSystemService(ClipboardManager::class.java)
            clipboard?.setPrimaryClip(
                ClipData.newPlainText("Kotier APK 下载地址", info.downloadUrl)
            )
            Toast.makeText(context, "下载链接已复制", Toast.LENGTH_SHORT).show()
        }
        Dialog(
            onDismissRequest = { showUpdateDialog = false },
            properties = DialogProperties(usePlatformDefaultWidth = false),
        ) {
            Surface(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp)
                    .height(updateDialogHeight),
                shape = RoundedCornerShape(18.dp),
                color = MaterialTheme.colorScheme.surface,
                tonalElevation = 2.dp,
                shadowElevation = 16.dp,
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(horizontal = 14.dp, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = "发现新版本 v${info.latestVersion}",
                        style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                    )

                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxWidth()
                            .onSizeChanged { updateNotesViewportHeightPx = it.height },
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .verticalScroll(updateNotesScrollState)
                                .padding(end = 14.dp),
                        ) {
                            UpdateNotesText(
                                text = info.releaseNotes.ifEmpty { "暂无更新说明" },
                                onOpenUrl = { url ->
                                    try {
                                        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                                    } catch (e: Exception) {
                                        Toast.makeText(context, "无法打开链接", Toast.LENGTH_LONG).show()
                                    }
                                },
                            )
                            Spacer(Modifier.height(12.dp))
                            Text(
                                text = "↑↓ 可上下滑动查看完整更新内容",
                                fontSize = 11.sp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }

                        if (updateNotesScrollState.maxValue > 0 && updateNotesViewportHeightPx > 0) {
                            val trackColor = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.12f)
                            val thumbColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.72f)
                            Box(
                                modifier = Modifier
                                    .align(Alignment.CenterEnd)
                                    .fillMaxHeight()
                                    .width(6.dp)
                                    .padding(vertical = 4.dp)
                                    .drawBehind {
                                        val viewportHeight = size.height
                                        val maxScroll = updateNotesScrollState.maxValue.toFloat()
                                        val thumbHeight = (
                                            viewportHeight * viewportHeight /
                                                (viewportHeight + maxScroll)
                                            ).coerceAtLeast(24.dp.toPx()).coerceAtMost(viewportHeight)
                                        val thumbTop = (
                                            viewportHeight - thumbHeight
                                            ) * (updateNotesScrollState.value / maxScroll)
                                        drawRoundRect(
                                            color = trackColor,
                                            cornerRadius = androidx.compose.ui.geometry.CornerRadius(size.width / 2f),
                                        )
                                        drawRoundRect(
                                            color = thumbColor,
                                            topLeft = androidx.compose.ui.geometry.Offset(0f, thumbTop),
                                            size = androidx.compose.ui.geometry.Size(size.width, thumbHeight),
                                            cornerRadius = androidx.compose.ui.geometry.CornerRadius(size.width / 2f),
                                        )
                                    },
                            )
                        }
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        OutlinedButton(
                            onClick = openDownloadUrl,
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 44.dp),
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 6.dp),
                        ) {
                            Text("浏览器下载", fontSize = 12.sp)
                        }
                        OutlinedButton(
                            onClick = copyDownloadUrl,
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 44.dp),
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 6.dp),
                        ) {
                            AppIcon(
                                AppIcons.Copy,
                                contentDescription = null,
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(Modifier.width(4.dp))
                            Text("复制链接", fontSize = 12.sp)
                        }
                    }
                    Text(
                        text = "下载地址（点击可打开，也可以复制）",
                        fontSize = 11.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Surface(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable(onClick = openDownloadUrl),
                        shape = RoundedCornerShape(7.dp),
                        color = MaterialTheme.colorScheme.primary.copy(alpha = 0.08f),
                    ) {
                        SelectionContainer {
                            Text(
                                text = info.downloadUrl.replace("/", "/\u200B"),
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 7.dp),
                                fontSize = 11.sp,
                                lineHeight = 16.sp,
                                color = MaterialTheme.colorScheme.primary,
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                    ) {
                        TextButton(onClick = { showUpdateDialog = false }) {
                            Text("取消", fontSize = 13.sp)
                        }
                        Button(
                            onClick = {
                                isDownloading = true
                                scope.launch {
                                    val err = UpdateChecker(context).downloadAndInstall(info) { pct ->
                                        downloadProgress = pct
                                    }
                                    isDownloading = false
                                    showUpdateDialog = false
                                    if (err != null) {
                                        Toast.makeText(context, err, Toast.LENGTH_LONG).show()
                                    }
                                }
                            },
                            enabled = !isDownloading,
                            shape = RoundedCornerShape(999.dp),
                            contentPadding = PaddingValues(horizontal = 14.dp, vertical = 7.dp),
                        ) {
                            Text(if (isDownloading) "下载中 ${downloadProgress}%" else "下载更新", fontSize = 13.sp)
                        }
                    }
                }
            }
        }
    }

    Scaffold(
        containerColor = Color.Transparent,
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = { CompactTopBar("设置") }
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 10.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            SectionHeader("通用")
            SettingsCard {
                SettingSwitch(label = "跟随系统", value = followSystem) { v ->
                    followSystem = v; repo.followSystemTheme = v
                    if (v) { darkMode = false; repo.darkMode = false }
                    // 通知主题变化
                    themeListener.onThemeChanged(v, if (v) false else darkMode)
                }
                if (!followSystem) {
                    HorizontalDivider()
                    SettingSwitch(label = "深色模式", value = darkMode) { v ->
                        darkMode = v; repo.darkMode = v
                        // 通知主题变化
                        themeListener.onThemeChanged(followSystem, v)
                    }
                }
            }

            SectionHeader("日志")
            SettingsCard {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    AppIcon(AppIcons.Terminal, contentDescription = null, modifier = Modifier.size(20.dp))
                    Spacer(Modifier.width(10.dp))
                    Text("日志级别", modifier = Modifier.weight(1f), fontSize = 13.sp)
                    var expanded by remember { mutableStateOf(false) }
                    Box {
                        TextButton(onClick = { expanded = true }) { Text(logLevel.uppercase()) }
                        DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                            listOf("debug", "info", "warn", "error").forEach { level ->
                                DropdownMenuItem(
                                    text = { Text(level.uppercase()) },
                                    onClick = { logLevel = level; repo.logLevel = level; expanded = false }
                                )
                            }
                        }
                    }
                }
                HorizontalDivider()
                ListItem(
                    headlineContent = { Text("查看运行日志", fontSize = 13.sp) },
                    trailingContent = { AppIcon(AppIcons.ChevronRight, contentDescription = null) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { onNavigateToLog?.invoke() }
                )
            }

            SectionHeader("关于")
            SettingsCard {
                InfoRow("版本", "${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})")
                InfoRow("运行平台", "Android")
                InfoRow("后端", "EasyTier JNI")
                HorizontalDivider()
                ListItem(
                    headlineContent = { Text("GitHub 项目", fontSize = 13.sp) },
                    supportingContent = { Text("github.com/wottyup/kotier", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant) },
                    trailingContent = { AppIcon(AppIcons.ChevronRight, contentDescription = null) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable {
                            val intent = Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/wottyup/kotier"))
                            context.startActivity(intent)
                        }
                )
                HorizontalDivider()
                ListItem(
                    headlineContent = { Text("服务基于 EasyTier", fontSize = 13.sp) },
                    supportingContent = { Text("easytier.cn", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant) },
                    trailingContent = { AppIcon(AppIcons.ChevronRight, contentDescription = null) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable {
                            val intent = Intent(Intent.ACTION_VIEW, Uri.parse("https://easytier.cn"))
                            context.startActivity(intent)
                        }
                )
                HorizontalDivider()
                ListItem(
                    headlineContent = { Text("项目网站", fontSize = 13.sp) },
                    supportingContent = { Text("k.wotty.app", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant) },
                    trailingContent = { AppIcon(AppIcons.ChevronRight, contentDescription = null) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable {
                            val intent = Intent(Intent.ACTION_VIEW, Uri.parse("https://k.wotty.app"))
                            context.startActivity(intent)
                        }
                )
                HorizontalDivider()
                ListItem(
                    headlineContent = {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            if (isCheckingUpdate) {
                                CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp)
                                Spacer(Modifier.width(8.dp))
                            }
                            Text(if (isCheckingUpdate) "检查中..." else "检查更新", fontSize = 13.sp)
                        }
                    },
                    trailingContent = { AppIcon(AppIcons.ChevronRight, contentDescription = null) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable(enabled = !isCheckingUpdate && !isDownloading) {
                            isCheckingUpdate = true
                            scope.launch {
                                val result = UpdateChecker(context).check()
                                isCheckingUpdate = false
                                when (result) {
                                    is UpdateChecker.Result.Available -> {
                                        updateInfo = result.info
                                        showUpdateDialog = true
                                    }
                                    is UpdateChecker.Result.Unavailable -> {
                                        Toast.makeText(context, result.reason, Toast.LENGTH_SHORT).show()
                                    }
                                }
                            }
                        }
                )
            }

            Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                TextButton(
                    onClick = { showClearDialog = true },
                    colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error)
                ) {
                    AppIcon(AppIcons.DeleteSweep, contentDescription = null)
                    Spacer(Modifier.width(6.dp))
                    Text("清除所有数据")
                }
            }

            Spacer(Modifier.height(20.dp))
        }
    }
}

private const val UPDATE_URL_ANNOTATION = "kotier-update-url"
private val UPDATE_URL_PATTERN =
    Regex("""\[([^]]+)\]\((https?://[^)\s]+)\)|https?://[^\s)]+""")

@Composable
private fun UpdateNotesText(text: String, onOpenUrl: (String) -> Unit) {
    val linkColor = MaterialTheme.colorScheme.primary
    val annotated = buildAnnotatedString {
        var cursor = 0
        UPDATE_URL_PATTERN.findAll(text).forEach { match ->
            append(text.substring(cursor, match.range.first))
            val markdownUrl = match.groups[2]?.value
            val url = markdownUrl ?: match.value.trimEnd('.', ',', '。', '，', '；', ';')
            val label = match.groups[1]?.value ?: url
            pushStringAnnotation(UPDATE_URL_ANNOTATION, url)
            withStyle(SpanStyle(color = linkColor, textDecoration = TextDecoration.Underline)) {
                append(label)
            }
            pop()
            if (markdownUrl == null && match.value.length > url.length) {
                append(match.value.removePrefix(url))
            }
            cursor = match.range.last + 1
        }
        append(text.substring(cursor))
    }

    ClickableText(
        text = annotated,
        modifier = Modifier.fillMaxWidth(),
        style = LocalTextStyle.current.copy(
            fontSize = 13.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        ),
        onClick = { offset ->
            annotated
                .getStringAnnotations(UPDATE_URL_ANNOTATION, offset, offset)
                .firstOrNull()
                ?.let { onOpenUrl(it.item) }
        },
    )
}

@Composable
private fun SectionHeader(title: String) {
    Text(
        title, style = MaterialTheme.typography.labelSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 4.dp)
    )
}

@Composable
private fun SettingsCard(content: @Composable ColumnScope.() -> Unit) {
    Card(
        shape = RoundedCornerShape(9.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface)
    ) {
        Column(modifier = Modifier.padding(horizontal = 4.dp, vertical = 2.dp), content = content)
    }
}

@Composable
private fun SettingSwitch(label: String, value: Boolean, hint: String? = null, onChanged: (Boolean) -> Unit = {}) {
    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(label, fontSize = 13.sp)
            if (hint != null) Text(hint, fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = value, onCheckedChange = onChanged)
    }
}

@Composable
private fun InfoRow(title: String, value: String) {
    ListItem(
        headlineContent = { Text(title, fontSize = 13.sp) },
        trailingContent = { Text(value, fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant) }
    )
}

val LocalSettingsRepository = staticCompositionLocalOf<SettingsRepository> {
    error("SettingsRepository not provided")
}

// 主题变化监听器
class ThemeChangeListener(
    val onThemeChanged: (followSystem: Boolean, darkMode: Boolean) -> Unit
)

val LocalThemeChangeListener = staticCompositionLocalOf<ThemeChangeListener> {
    error("ThemeChangeListener not provided")
}
