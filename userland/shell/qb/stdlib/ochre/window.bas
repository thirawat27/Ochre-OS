'===============================================================================
' Ochre - a window with the controls of the system ('$IMPORT:'ochre.window')
'===============================================================================
' Make the controls once, then wait for what the user does with them. Each has a number.
' Items stand one in a line, CHR$(10). docs/BASIC.md has the tables.
'
'   Window_Open "Greeter", 420, 260
'   ok = Window_Button&("Greet", -1)
'   DO
'       SELECT CASE Window_Wait&
'           CASE ok: Window_Toast "Hello"
'           CASE WINDOW_CLOSED: EXIT DO
'       END SELECT
'   LOOP
'===============================================================================

'$IMPORT:'ochre.core'

CONST WINDOW_CLOSED = -1

DECLARE LIBRARY
    SUB ochre_panel ()
END DECLARE

' Makes the window; it shows at the first Window_Wait&.
SUB Window_Open (title AS STRING, OPTIONAL wide AS LONG = 480, OPTIONAL high AS LONG = 360, OPTIONAL isResizable AS LONG = -1)
    ochre_panel
    Ochre_PassText title
    ochre_number wide
    ochre_number high
    ochre_number isResizable
    Ochre_Do "window.open"
END SUB

' Another title.
SUB Window_SetTitle (title AS STRING)
    Ochre_PassText title
    Ochre_Do "window.title"
END SUB

' A short message that goes away by itself.
SUB Window_Toast (message AS STRING)
    Ochre_PassText message
    Ochre_Do "window.toast"
END SUB

' Closes the window. The program goes on.
SUB Window_Close ()
    Ochre_Do "window.close"
END SUB

' A text.
FUNCTION Window_Label& (caption AS STRING)
    Ochre_PassText caption
    Window_Label& = Ochre_Call#("window.label")
END FUNCTION

' A button; main is -1 for the most important one.
FUNCTION Window_Button& (caption AS STRING, OPTIONAL main AS LONG = 0)
    Ochre_PassText caption
    ochre_number main
    Window_Button& = Ochre_Call#("window.button")
END FUNCTION

' A field for text; kind is "", "password" or "lines".
FUNCTION Window_TextField& (caption AS STRING, OPTIONAL content AS STRING = "", OPTIONAL kind AS STRING = "")
    Ochre_PassText caption
    Ochre_PassText content
    Ochre_PassText kind
    Window_TextField& = Ochre_Call#("window.field")
END FUNCTION

' A field for a number, with - and +.
FUNCTION Window_Number& (caption AS STRING, value AS DOUBLE, low AS DOUBLE, high AS DOUBLE, OPTIONAL stepSize AS DOUBLE = 1)
    Ochre_PassText caption
    ochre_number value
    ochre_number low
    ochre_number high
    ochre_number stepSize
    Window_Number& = Ochre_Call#("window.number")
END FUNCTION

' A check box.
FUNCTION Window_CheckBox& (caption AS STRING, OPTIONAL isOn AS LONG = 0)
    Ochre_PassText caption
    ochre_number isOn
    Window_CheckBox& = Ochre_Call#("window.checkbox")
END FUNCTION

' A switch.
FUNCTION Window_Switch& (caption AS STRING, OPTIONAL isOn AS LONG = 0)
    Ochre_PassText caption
    ochre_number isOn
    Window_Switch& = Ochre_Call#("window.switch")
END FUNCTION

' A slider; stepSize 0 is without steps.
FUNCTION Window_Slider& (caption AS STRING, value AS DOUBLE, low AS DOUBLE, high AS DOUBLE, OPTIONAL stepSize AS DOUBLE = 0)
    Ochre_PassText caption
    ochre_number value
    ochre_number low
    ochre_number high
    ochre_number stepSize
    Window_Slider& = Ochre_Call#("window.slider")
END FUNCTION

' One of a few, in a menu that opens.
FUNCTION Window_Choice& (caption AS STRING, items AS STRING, OPTIONAL chosen AS LONG = 0)
    Ochre_PassText caption
    Ochre_PassText items
    ochre_number chosen
    Window_Choice& = Ochre_Call#("window.choice")
END FUNCTION

' A list to choose from.
FUNCTION Window_List& (caption AS STRING, items AS STRING, OPTIONAL chosen AS LONG = 0, OPTIONAL height AS LONG = 160)
    Ochre_PassText caption
    Ochre_PassText items
    ochre_number chosen
    ochre_number height
    Window_List& = Ochre_Call#("window.list")
END FUNCTION

' A picture from a path, or app:NAME for one that came with the app.
FUNCTION Window_Picture& (file AS STRING, OPTIONAL wide AS LONG = 0, OPTIONAL high AS LONG = 0)
    Ochre_PassText file
    ochre_number wide
    ochre_number high
    Window_Picture& = Ochre_Call#("window.picture")
END FUNCTION

' A bar from 0 to 100; less than 0 while nobody knows how long.
FUNCTION Window_Progress& (caption AS STRING, OPTIONAL percent AS DOUBLE = 0)
    Ochre_PassText caption
    ochre_number percent
    Window_Progress& = Ochre_Call#("window.progress")
END FUNCTION

' A menu in the title bar; an item - is a line.
FUNCTION Window_Menu& (title AS STRING, items AS STRING)
    Ochre_PassText title
    Ochre_PassText items
    Window_Menu& = Ochre_Call#("window.menu")
END FUNCTION

' An event again and again; 0 seconds stops it.
FUNCTION Window_Timer& (seconds AS DOUBLE)
    ochre_number seconds
    Window_Timer& = Ochre_Call#("window.timer")
END FUNCTION

' A large text.
SUB Window_Heading (caption AS STRING)
    Ochre_PassText caption
    Ochre_Do "window.heading"
END SUB

' A small gray text.
SUB Window_Note (caption AS STRING)
    Ochre_PassText caption
    Ochre_Do "window.note"
END SUB

' Room between two controls.
SUB Window_Space (height AS LONG)
    ochre_number height
    Ochre_Do "window.space"
END SUB

' A line between two controls.
SUB Window_Line ()
    Ochre_Do "window.line"
END SUB

' What is made until Window_End stands side by side.
SUB Window_BeginRow ()
    Ochre_Do "window.row"
END SUB

' What is made until Window_End stands on a card.
SUB Window_BeginGroup (OPTIONAL title AS STRING = "")
    Ochre_PassText title
    Ochre_Do "window.group"
END SUB

' Ends the row or the group that began last.
SUB Window_End ()
    Ochre_Do "window.end"
END SUB

' A new page: what is made after it stands there.
FUNCTION Window_Page& (title AS STRING)
    Ochre_PassText title
    Window_Page& = Ochre_Call#("window.page")
END FUNCTION

' Shows a page.
SUB Window_ShowPage (page AS LONG)
    ochre_number page
    Ochre_Do "window.show_page"
END SUB

' The page that shows.
FUNCTION Window_CurrentPage& ()
    Window_CurrentPage& = Ochre_Call#("window.page_now")
END FUNCTION

' 0 takes the tabs away.
SUB Window_ShowTabs (isOn AS LONG)
    ochre_number isOn
    Ochre_Do "window.tabs"
END SUB

' Takes a control out of the order and puts it at this place.
SUB Window_Place (id AS LONG, x AS LONG, y AS LONG, wide AS LONG, high AS LONG)
    ochre_number id
    ochre_number x
    ochre_number y
    ochre_number wide
    ochre_number high
    Ochre_Do "window.place"
END SUB

' Another size than the usual one; 0 leaves it.
SUB Window_SetSize (id AS LONG, wide AS LONG, high AS LONG)
    ochre_number id
    ochre_number wide
    ochre_number high
    Ochre_Do "window.size"
END SUB

' The text of a control.
FUNCTION Window_Text$ (id AS LONG)
    ochre_number id
    Window_Text$ = Ochre_CallText$("window.text")
END FUNCTION

' Another text.
SUB Window_SetText (id AS LONG, content AS STRING)
    ochre_number id
    Ochre_PassText content
    Ochre_Do "window.set_text"
END SUB

' The value of a control.
FUNCTION Window_Value# (id AS LONG)
    ochre_number id
    Window_Value# = Ochre_Call#("window.value")
END FUNCTION

' Another value.
SUB Window_SetValue (id AS LONG, value AS DOUBLE)
    ochre_number id
    ochre_number value
    Ochre_Do "window.set_value"
END SUB

' All items of a choice, a list or a menu.
FUNCTION Window_Items$ (id AS LONG)
    ochre_number id
    Window_Items$ = Ochre_CallText$("window.items")
END FUNCTION

' Other items.
SUB Window_SetItems (id AS LONG, items AS STRING)
    ochre_number id
    Ochre_PassText items
    Ochre_Do "window.set_items"
END SUB

' One more item at the end.
SUB Window_AddItem (id AS LONG, item AS STRING)
    ochre_number id
    Ochre_PassText item
    Ochre_Do "window.add_item"
END SUB

' 0 makes a control gray.
SUB Window_Enable (id AS LONG, isOn AS LONG)
    ochre_number id
    ochre_number isOn
    Ochre_Do "window.enable"
END SUB

' 0 hides a control.
SUB Window_Show (id AS LONG, isOn AS LONG)
    ochre_number id
    ochre_number isOn
    Ochre_Do "window.show"
END SUB

' The keys go to this control.
SUB Window_Focus (id AS LONG)
    ochre_number id
    Ochre_Do "window.focus"
END SUB

' Size of the letters, bold and color of a label; 0 for the usual.
SUB Window_SetStyle (id AS LONG, size AS LONG, OPTIONAL isBold AS LONG = 0, OPTIONAL ink AS _UNSIGNED LONG = 0)
    ochre_number id
    ochre_number size
    ochre_number isBold
    ochre_number ink
    Ochre_Do "window.style"
END SUB

' Takes a control away for good.
SUB Window_Remove (id AS LONG)
    ochre_number id
    Ochre_Do "window.remove"
END SUB

' Waits until something happens; the number of the control.
FUNCTION Window_Wait& ()
    Window_Wait& = Ochre_Call#("window.wait")
END FUNCTION

' The same, but 0 when so much time is over.
FUNCTION Window_WaitFor& (seconds AS DOUBLE)
    ochre_number seconds
    Window_WaitFor& = Ochre_Call#("window.wait_for")
END FUNCTION

' What happened: "click", "change", "enter", "choose", "timer", "page" or "close".
FUNCTION Window_Event$ ()
    Window_Event$ = Ochre_CallText$("window.event")
END FUNCTION
