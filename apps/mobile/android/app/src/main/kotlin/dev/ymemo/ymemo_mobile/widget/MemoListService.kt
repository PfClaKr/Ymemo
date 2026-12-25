package dev.ymemo.ymemo_mobile.widget

import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.widget.RemoteViews
import android.widget.RemoteViewsService
import dev.ymemo.ymemo_mobile.R

/** Supplies the rows of [MemoListWidget]; the launcher binds to it to scroll the list. */
class MemoListService : RemoteViewsService() {
    override fun onGetViewFactory(intent: Intent): RemoteViewsFactory =
        MemoListFactory(
            applicationContext,
            intent.getIntExtra(
                AppWidgetManager.EXTRA_APPWIDGET_ID,
                AppWidgetManager.INVALID_APPWIDGET_ID,
            ),
        )
}

/**
 * One list widget's rows.
 *
 * The widget id matters now that a widget can be set to a folder and a color: two list
 * widgets on the same home screen are two factories, told apart by the data uri
 * `MemoListWidget` puts on the intent, and each reads its own settings here.
 */
private class MemoListFactory(
    private val context: Context,
    private val widgetId: Int,
) : RemoteViewsService.RemoteViewsFactory {

    /** Read once per `notifyAppWidgetViewDataChanged`, so a row cannot change mid-scroll. */
    private var rows: List<Pair<Boolean, Entry>> = emptyList()
    private var chrome = Chromes(context, WidgetStore.THEME_COLOR)

    override fun onCreate() = onDataSetChanged()

    override fun onDataSetChanged() {
        val snapshot = WidgetStore.read(context)
        val picks = WidgetStore.listPicks(context, widgetId)
        val folder = snapshot.resolveFolder(WidgetStore.listFolder(context, widgetId), picks)
        rows = if (snapshot.hidden) emptyList() else snapshot.rows(folder, picks)
        // Re-read with the rows: a color chosen from the gear arrives as a data-set change,
        // and rows drawn in the old ink would sit on the new paper until something else moved.
        chrome = Chromes(context, WidgetStore.listColor(context, widgetId))
    }

    override fun onDestroy() {
        rows = emptyList()
    }

    override fun getCount() = rows.size

    override fun getViewAt(position: Int): RemoteViews {
        val views = RemoteViews(context.packageName, R.layout.widget_list_item)
        // The launcher can still ask for a row of the longer list it had a moment ago, and
        // an exception in here takes the whole app down with the widget.
        val (isFolder, entry) = rows.getOrNull(position) ?: return views

        chrome.paint(views, R.id.row_card, "setColorFilter") { wash(entry.color, it.card) }
        // As see-through as the widget's own card, or the rows would float solid on a
        // translucent widget.
        views.setInt(R.id.row_card, "setImageAlpha", WidgetStore.listAlpha(context, widgetId) * 255 / 100)
        views.setInt(R.id.row_stripe, "setColorFilter", Palette.swatch(entry.color))
        views.setInt(R.id.row_icon, "setColorFilter", Palette.ink(entry.color))
        views.setImageViewResource(
            R.id.row_icon,
            if (isFolder) R.drawable.ic_widget_folder else R.drawable.ic_widget_note,
        )
        chrome.paint(views, R.id.row_title, "setTextColor") { it.ink }
        chrome.paint(views, R.id.row_body, "setTextColor") { it.muted }
        views.setTextViewText(
            R.id.row_title,
            entry.title.ifEmpty { Locales.localized(context).getString(R.string.widget_untitled) },
        )
        views.setTextViewText(R.id.row_body, entry.line)
        views.setViewVisibility(
            R.id.row_body,
            if (entry.line.isEmpty()) android.view.View.GONE else android.view.View.VISIBLE,
        )

        views.setOnClickFillInIntent(
            R.id.row_root,
            Launch.fillIn(if (isFolder) Launch.OPEN_FOLDER else Launch.OPEN_MEMO, entry.id),
        )
        return views
    }

    /**
     * A row's card: a thin pour of the memo's colour over the widget's own card, mixed
     * opaque; the widget's opacity is applied to the card as a whole.
     *
     * [WASH] percent, half the app list's 16% (`paletteRow`). On a home screen, beside other
     * apps' widgets and on a dark launcher especially, 16% turned every row a muddy band of
     * colour — too loud for a list you glance at; the stripe beside each title already says
     * which colour a memo is.
     */
    private fun wash(color: String, under: Int): Int {
        val over = Palette.swatch(color)
        fun mix(shift: Int) =
            (((over shr shift) and 0xFF) * WASH + ((under shr shift) and 0xFF) * (100 - WASH)) / 100
        return (0xFF shl 24) or (mix(16) shl 16) or (mix(8) shl 8) or mix(0)
    }

    /** Nothing to show while a row is being fetched: the snapshot is already in memory. */
    override fun getLoadingView(): RemoteViews? = null

    override fun getViewTypeCount() = 1

    override fun getItemId(position: Int) = position.toLong()

    override fun hasStableIds() = false
}

/** How much of a memo's colour washes its row in the list widget, in percent; see `wash`. */
private const val WASH = 8
