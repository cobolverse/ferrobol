      *> READ with neither AT END nor NOT AT END: the file status tells
       IDENTIFICATION DIVISION.
       PROGRAM-ID. READBARE.
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT RB-FILE ASSIGN TO "readbare.dat"
               ORGANIZATION IS LINE SEQUENTIAL
               FILE STATUS IS FS.
       DATA DIVISION.
       FILE SECTION.
       FD RB-FILE.
       01 RB-REC PIC X(10).
       WORKING-STORAGE SECTION.
       01 FS PIC XX.
       PROCEDURE DIVISION.
       MAIN.
           OPEN OUTPUT RB-FILE.
           MOVE "ONE" TO RB-REC.
           WRITE RB-REC.
           MOVE "TWO" TO RB-REC.
           WRITE RB-REC.
           CLOSE RB-FILE.
           OPEN INPUT RB-FILE.
           READ RB-FILE.
           PERFORM UNTIL FS NOT = "00"
               DISPLAY "GOT " RB-REC
               READ RB-FILE
           END-PERFORM.
           DISPLAY "STATUS " FS.
           CLOSE RB-FILE.
           STOP RUN.
