       IDENTIFICATION DIVISION.
       PROGRAM-ID. EXITPARA.
      * EXIT PARAGRAPH, EXIT PERFORM [CYCLE] and EXIT PROGRAM.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 N      PIC 9(3) VALUE 0.
       01 I      PIC 9(3) VALUE 0.
       01 HITS   PIC 9(3) VALUE 0.
       01 FLAG   PIC X VALUE "N".
       PROCEDURE DIVISION.
       MAIN-PARA.
           MOVE 5 TO N
           PERFORM CHECK-N
           MOVE 0 TO N
           PERFORM CHECK-N
           PERFORM 3 TIMES
               ADD 1 TO I
               PERFORM COUNT-ODD
           END-PERFORM
           DISPLAY "HITS=" HITS
           MOVE 0 TO I
           PERFORM UNTIL I > 9
               ADD 1 TO I
               IF I = 2 OR I = 4
                   EXIT PERFORM CYCLE
               END-IF
               IF I = 7
                   EXIT PERFORM
               END-IF
               DISPLAY "UNTIL I=" I
           END-PERFORM
           DISPLAY "AFTER UNTIL I=" I
           MOVE 0 TO I
           PERFORM 6 TIMES
               ADD 1 TO I
               IF I = 3
                   EXIT PERFORM CYCLE
               END-IF
               IF I = 5
                   EXIT PERFORM
               END-IF
               DISPLAY "TIMES I=" I
           END-PERFORM
           DISPLAY "AFTER TIMES I=" I
           EXIT PROGRAM
           DISPLAY "EXIT PROGRAM IGNORED IN MAIN".
       FALL-1.
           DISPLAY "FALL-1 START"
           IF FLAG = "N"
               EXIT PARAGRAPH
           END-IF
           DISPLAY "FALL-1 NOT REACHED".
       FALL-2.
           DISPLAY "FALL-2 REACHED"
           STOP RUN.
       CHECK-N.
           IF N = 0
               DISPLAY "N IS ZERO, LEAVING"
               EXIT PARAGRAPH
           END-IF
           DISPLAY "N=" N.
       COUNT-ODD.
           PERFORM 2 TIMES
               IF I = 2
                   EXIT PARAGRAPH
               END-IF
               ADD 1 TO HITS
           END-PERFORM
           DISPLAY "COUNTED I=" I.
