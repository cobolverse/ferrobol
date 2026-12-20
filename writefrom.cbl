       IDENTIFICATION DIVISION.
       PROGRAM-ID. WRITEFROM.
      * WRITE record FROM source: moves the source (a data item, a
      * literal or a figurative constant) into the record, then writes it.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 EOF-FLAG    PIC 9 VALUE 0.
       01 LINE-OUT    PIC X(12) VALUE "from an item".
       FD WF-FILE.
       01 WF-REC      PIC X(12).
       PROCEDURE DIVISION.
       MAIN.
           OPEN OUTPUT WF-FILE
           WRITE WF-REC FROM LINE-OUT
           WRITE WF-REC FROM "a literal"
           WRITE WF-REC FROM ALL "*"
           CLOSE WF-FILE
           OPEN INPUT WF-FILE
       READ-LOOP.
           READ WF-FILE AT END MOVE 1 TO EOF-FLAG
           IF EOF-FLAG = 1
               GO TO DONE-P
           END-IF
           DISPLAY "[" WF-REC "]"
           GO TO READ-LOOP.
       DONE-P.
           CLOSE WF-FILE
           STOP RUN.
