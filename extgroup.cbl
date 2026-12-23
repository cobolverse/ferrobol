      * An EXTERNAL record is shared as bytes, FILLER and tables included;
      * ANY LENGTH takes a group; functions take a reference modification.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. EXTGROUP.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 REC-A EXTERNAL.
          05 FILLER    PIC X(2).
          05 A-NAME    PIC X(6).
          05 A-ROW     OCCURS 3 TIMES.
             10 A-QTY  PIC 9(3).
             10 A-BIN  PIC S9(4) COMP.
       01 REC-B EXTERNAL.
          05 FILLER    PIC 9(5).
          05 B-TOTAL   PIC S9(5) COMP-3.
       01 LINE-TEXT    PIC X(12) VALUE "ab  cd  efgh".
       01 PAIR.
          05 P-ONE     PIC X(3) VALUE "one".
          05 P-TWO     PIC 9(2) VALUE 42.
       01 N            PIC 9(2) VALUE 5.
       01 K            PIC 9(1) VALUE 3.
       PROCEDURE DIVISION.
       MAIN.
           MOVE SPACES TO REC-A.
           MOVE "widget" TO A-NAME.
           MOVE 7 TO A-QTY(2).
           MOVE -12 TO A-BIN(2).
           MOVE 0 TO B-TOTAL.
           CALL 'ADDUP' USING PAIR K.
           DISPLAY "TOTAL " B-TOTAL.
           DISPLAY "NAME [" A-NAME "] " A-QTY(3).
           DISPLAY "[" FUNCTION UPPER-CASE(LINE-TEXT(5:2)) "]".
           DISPLAY "[" FUNCTION TRIM(LINE-TEXT(3:N)) "]".
           DISPLAY PAIR.
           STOP RUN.

       IDENTIFICATION DIVISION.
       PROGRAM-ID. ADDUP.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 PAD          PIC X(9) VALUE "untouched".
       01 REC-B EXTERNAL.
          05 FILLER    PIC 9(5).
          05 B-TOTAL   PIC S9(5) COMP-3.
       01 REC-A EXTERNAL.
          05 FILLER    PIC X(2).
          05 A-NAME    PIC X(6).
          05 A-ROW     OCCURS 3 TIMES.
             10 A-QTY  PIC 9(3).
             10 A-BIN  PIC S9(4) COMP.
       LINKAGE SECTION.
       01 LK-ANY       PIC X ANY LENGTH.
       01 LK-N         PIC 9(1).
       PROCEDURE DIVISION USING LK-ANY LK-N.
           DISPLAY "GOT [" LK-ANY "] " LK-N.
           COMPUTE B-TOTAL = A-QTY(2) * A-BIN(2) - LK-N.
           MOVE "gadget" TO A-NAME.
           MOVE 250 TO A-QTY(3).
           MOVE "two" TO LK-ANY(1:3).
           DISPLAY PAD.
           GOBACK.
