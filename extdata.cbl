       IDENTIFICATION DIVISION.
       PROGRAM-ID. EXTDATA.
      * EXTERNAL data items: every program unit that declares the same
      * EXTERNAL item (or an item inside an EXTERNAL record) shares one
      * storage, with no USING needed.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 COUNTER PIC 9(3) EXTERNAL.
       01 SHARED-REC EXTERNAL.
          05 LAST-CALLER PIC X(8).
          05 HITS PIC 9 OCCURS 3 TIMES.
       01 LOCAL-N PIC 9(3) VALUE 7.
       01 I PIC 9.
       PROCEDURE DIVISION.
       MAIN.
           MOVE 100 TO COUNTER
           MOVE "MAIN" TO LAST-CALLER
           CALL 'BUMPER'
           CALL 'BUMPER'
           DISPLAY "COUNTER=" COUNTER " LAST=" LAST-CALLER
           PERFORM VARYING I FROM 1 BY 1 UNTIL I > 3
               DISPLAY "HITS(" I ")=" HITS(I)
           END-PERFORM
           CALL 'PEEK'
           DISPLAY "LOCAL-N=" LOCAL-N
           STOP RUN.

       IDENTIFICATION DIVISION.
       PROGRAM-ID. BUMPER.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 COUNTER PIC 9(3) EXTERNAL.
       01 SHARED-REC EXTERNAL.
          05 LAST-CALLER PIC X(8).
          05 HITS PIC 9 OCCURS 3 TIMES.
      * not EXTERNAL: this unit's own item, despite the shared name
       01 LOCAL-N PIC 9(3) VALUE 1.
       PROCEDURE DIVISION.
           ADD 1 TO COUNTER
           COMPUTE HITS(2) = HITS(2) + 1
           ADD 5 TO LOCAL-N
           MOVE "BUMPER" TO LAST-CALLER
           GOBACK.

       IDENTIFICATION DIVISION.
       PROGRAM-ID. PEEK.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 COUNTER PIC 9(3) EXTERNAL.
       PROCEDURE DIVISION.
           DISPLAY "PEEK SEES " COUNTER
           GOBACK.
