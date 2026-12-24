'===============================================================================
' Ochre - programs, notifications, files and the app itself ('$IMPORT:'ochre.system')
'===============================================================================
' The arguments of a program stand one in a line: "-l" + CHR$(10) + "/home/my files".
' docs/BASIC.md has them all.
'
'   IF System_Run&("tar", "-czf" + CHR$(10) + "/tmp/a.tar.gz" + CHR$(10) + "/home/a") = 0 THEN
'       System_Notify "Backup", "Done."
'   END IF
'===============================================================================

'$IMPORT:'ochre.core'

' Shows a notification.
SUB System_Notify (title AS STRING, OPTIONAL message AS STRING = "")
    Ochre_PassText title
    Ochre_PassText message
    Ochre_Do "system.notify"
END SUB

' Runs a program and gives its result; 0 is good.
FUNCTION System_Run& (program AS STRING, OPTIONAL arguments AS STRING = "")
    Ochre_PassText program
    Ochre_PassText arguments
    System_Run& = Ochre_Call#("system.run")
END FUNCTION

' Runs a program and gives what it wrote; System_Status& has its result.
FUNCTION System_Output$ (program AS STRING, OPTIONAL arguments AS STRING = "")
    Ochre_PassText program
    Ochre_PassText arguments
    System_Output$ = Ochre_CallText$("system.output")
END FUNCTION

' The result of the program that ran last.
FUNCTION System_Status& ()
    System_Status& = Ochre_Call#("system.status")
END FUNCTION

' Starts a program and does not wait; -1 if it could start.
FUNCTION System_Start& (program AS STRING, OPTIONAL arguments AS STRING = "")
    Ochre_PassText program
    Ochre_PassText arguments
    System_Start& = Ochre_Call#("system.start")
END FUNCTION

' Opens a file, a folder or an address with the program for it.
FUNCTION System_Open& (what AS STRING)
    Ochre_PassText what
    System_Open& = Ochre_Call#("system.open")
END FUNCTION

' "th" or "en".
FUNCTION System_Language$ ()
    System_Language$ = Ochre_CallText$("system.language")
END FUNCTION

' -1 if the system looks dark.
FUNCTION System_IsDark& ()
    System_IsDark& = Ochre_Call#("system.dark")
END FUNCTION

' The name of the user.
FUNCTION System_User$ ()
    System_User$ = Ochre_CallText$("system.user")
END FUNCTION

' The version of Ochre.
FUNCTION System_Version$ ()
    System_Version$ = Ochre_CallText$("system.version")
END FUNCTION

' -1 if a file of this name came with the app.
FUNCTION System_HasFile& (fileName AS STRING)
    Ochre_PassText fileName
    System_HasFile& = Ochre_Call#("system.has_file")
END FUNCTION

' A file that came with the app.
FUNCTION System_File$ (fileName AS STRING)
    Ochre_PassText fileName
    System_File$ = Ochre_CallText$("system.file")
END FUNCTION

' A whole file.
FUNCTION System_ReadFile$ (path AS STRING)
    Ochre_PassText path
    System_ReadFile$ = Ochre_CallText$("system.read")
END FUNCTION

' Makes or replaces a file.
SUB System_WriteFile (path AS STRING, content AS STRING)
    Ochre_PassText path
    Ochre_PassText content
    Ochre_Do "system.write"
END SUB

' Adds to the end of a file.
SUB System_AppendFile (path AS STRING, content AS STRING)
    Ochre_PassText path
    Ochre_PassText content
    Ochre_Do "system.append"
END SUB

' The names in a folder, one in a line; folders end in /. kinds as "png jpg", empty for all.
FUNCTION System_List$ (folder AS STRING, OPTIONAL kinds AS STRING = "")
    Ochre_PassText folder
    Ochre_PassText kinds
    System_List$ = Ochre_CallText$("system.list")
END FUNCTION

' A folder for the files of this program, with / at its end.
FUNCTION System_DataFolder$ ()
    System_DataFolder$ = Ochre_CallText$("system.data")
END FUNCTION
