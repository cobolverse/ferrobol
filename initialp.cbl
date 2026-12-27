       IDENTIFICATION DIVISION.
       PROGRAM-ID. INITIALP.
      * PROGRAM-ID ... IS INITIAL: the called program's WORKING-STORAGE
      * is back to its VALUEs on every CALL (issue 27, P02).
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 K PIC 9 VALUE 0.
       PROCEDURE DIVISION.
           PERFORM 3 TIMES
               CALL "SUBI" USING K
               CALL "SUBK"
           END-PERFORM.
           DISPLAY "K " K.
           STOP RUN.
       END PROGRAM INITIALP.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. SUBI IS INITIAL PROGRAM.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 N PIC 9 VALUE 1.
       01 T PIC X(4).
       01 TB.
          05 E PIC 9 OCCURS 3.
       LINKAGE SECTION.
       01 L PIC 9.
       PROCEDURE DIVISION USING L.
           DISPLAY "SUBI " N " [" T "] " E(2).
           ADD 1 TO N.
           MOVE "USED" TO T.
           MOVE 1 TO E(2).
           ADD 1 TO L.
           GOBACK.
       END PROGRAM SUBI.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. SUBK.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 N PIC 9 VALUE 1.
       PROCEDURE DIVISION.
           DISPLAY "SUBK " N.
           ADD 1 TO N.
           GOBACK.
       END PROGRAM SUBK.
