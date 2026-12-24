       IDENTIFICATION DIVISION.
       PROGRAM-ID. KEEPINT.
      * Numbers nothing looks at the digits of are kept as machine
      * integers (src/keep.rs). Here some are looked at, each in another
      * way, and some are not: the output must not show which.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A-CUT    PIC S99 VALUE 0.
       01 B-CUT    PIC S99V9 COMP-3 VALUE 0.
       01 C-UNS    PIC 9(3) VALUE 0.
       01 D-WIDE   PIC S9(9) VALUE -12345.
       01 E-BIG    PIC S9(15) VALUE 0.
       01 F-BIN    PIC S9(4) COMP VALUE 21.
       01 G-CNT    PIC 9(5) VALUE 0.
       01 R-NUM    PIC 9(6) VALUE 123456.
       01 R-TXT REDEFINES R-NUM PIC X(6).
       01 G-REC.
          05 G-ID  PIC 9(4) VALUE 42.
          05 G-AMT PIC S9(5)V99 VALUE 12.34.
       01 G-COPY.
          05 G-ID2  PIC 9(4).
          05 G-AMT2 PIC S9(5)V99.
       01 Q-REC.
          05 Q-ROW OCCURS 3 TIMES.
             10 Q-VAL PIC S9(5)V99 COMP-3.
             10 Q-SUM PIC S9(7)V99.
       01 T-TAB.
          05 T-N PIC 9(3) OCCURS 5 TIMES.
       01 U-TAB.
          05 U-N PIC 9(3) OCCURS 5 TIMES.
       01 S-NUM    PIC 9(5) VALUE 730.
       01 K-STATE  PIC 9 VALUE 2.
          88 K-LOW  VALUE 0 THRU 2.
          88 K-HIGH VALUE 9.
       01 L-NUM    PIC 9(5) VALUE 7.
       01 P        PIC 99 VALUE 0.
       01 W-TXT    PIC X(12).
       PROCEDURE DIVISION.
       MAIN.
           MOVE D-WIDE TO A-CUT B-CUT.
           DISPLAY "CUT " A-CUT " " B-CUT.
           COMPUTE A-CUT = A-CUT * 3.
           DISPLAY "CUT " A-CUT.
           MOVE 98765 TO C-UNS.
           DISPLAY "CUT " C-UNS.
           COMPUTE E-BIG = D-WIDE * 7654321 - F-BIN.
           DISPLAY "BIG " E-BIG.
           COMPUTE B-CUT ROUNDED = D-WIDE / 1000.
           DISPLAY "RND " B-CUT.
           MOVE R-TXT TO W-TXT.
           DISPLAY "RED " W-TXT.
           MOVE "000815" TO R-TXT.
           ADD 1 TO R-NUM.
           DISPLAY "RED " R-NUM.
           MOVE G-REC TO G-COPY.
           ADD 1 TO G-ID2.
           ADD 1 TO G-AMT2.
           DISPLAY "GRP " G-ID2 " " G-AMT2.
           PERFORM VARYING P FROM 1 BY 1 UNTIL P > 3
               COMPUTE Q-VAL(P) = P * 10 - 3.25
               COMPUTE Q-SUM(P) = Q-VAL(P) * 2 + G-CNT
               ADD 1 TO G-CNT
           END-PERFORM.
           DISPLAY "TAB " Q-VAL(1) " " Q-SUM(3) " " G-CNT.
           PERFORM VARYING P FROM 1 BY 1 UNTIL P > 5
               COMPUTE T-N(P) = P * 111
               COMPUTE U-N(P) = P * 111
           END-PERFORM.
           DISPLAY "ONE " T-TAB " " U-N(4).
           INSPECT S-NUM REPLACING ALL "7" BY "1".
           ADD 1 TO S-NUM.
           DISPLAY "INS " S-NUM.
           MOVE SPACES TO W-TXT.
           STRING L-NUM DELIMITED BY SIZE "/" DELIMITED BY SIZE
               INTO W-TXT.
           DISPLAY "STR " W-TXT.
           IF K-LOW DISPLAY "LOW".
           MOVE 9 TO K-STATE.
           IF K-HIGH DISPLAY "HIGH".
           STOP RUN.
